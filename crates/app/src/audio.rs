//! Audio sources for the standalone app. Every source feeds an [`AudioTap`] whose shared half
//! is handed to the interface.

use crate::config::{SourceConfig, SourceKind};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SizedSample;
use graticule_core::dsp::loudness::MAX_CHANNELS;
use graticule_core::net::{ServerReceiver, StreamInfo};
use graticule_core::tap::{AudioTap, SourceShared};
use graticule_core::testsignal::{SignalGen, TestSignal};
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn now_ms() -> u64 {
    graticule_core::registry::now_ms()
}

/// Non-blocking handoff for the [`AudioTap`] shared by the capture callback and the silence
/// keeper. If the other thread currently owns the tap, the caller skips its block instead of
/// blocking (the capture callback must never wait on a lock).
struct TapCell {
    busy: AtomicBool,
    tap: UnsafeCell<AudioTap>,
}

// SAFETY: `tap` is only accessed by the thread that successfully flips `busy` from false to true
// with `compare_exchange`; the guard resets the flag on scope exit (including panics).
unsafe impl Sync for TapCell {}

impl TapCell {
    fn new(tap: AudioTap) -> Self {
        Self { busy: AtomicBool::new(false), tap: UnsafeCell::new(tap) }
    }

    fn try_with<R>(&self, f: impl FnOnce(&mut AudioTap) -> R) -> Option<R> {
        if self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return None;
        }
        struct Release<'a>(&'a AtomicBool);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = Release(&self.busy);
        // SAFETY: holding `busy` grants exclusive access to the tap.
        Some(f(unsafe { &mut *self.tap.get() }))
    }
}

/// Feeds silence while a capture device delivers nothing. WASAPI loopback stops calling back
/// when nothing is playing, and the meters would otherwise freeze on the last level.
struct Keeper {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Keeper {
    fn start(tap: Arc<TapCell>, last: Arc<AtomicU64>, sample_rate: f32, channels: usize) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("graticule-silence".into())
            .spawn(move || {
                let mut fed_until = 0u64;
                while !stop2.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));
                    let now = now_ms();
                    let last_real = last.load(Ordering::Relaxed);
                    if now.saturating_sub(last_real) < 150 {
                        fed_until = now;
                        continue;
                    }
                    let from = fed_until.max(last_real);
                    let ms = now.saturating_sub(from).min(200);
                    let frames = (sample_rate as f64 * ms as f64 / 1000.0) as usize;
                    if frames == 0 {
                        continue;
                    }
                    if tap.try_with(|tap| tap.process(frames, channels, |_, _| 0.0, 0, |_, _| 0.0)).is_some() {
                        fed_until = now;
                    }
                }
            })
            .ok();
        Self { stop, thread }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct TestThread {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestThread {
    fn start(kind: TestSignal) -> (Self, Arc<SourceShared>) {
        const SR: f32 = 48_000.0;
        let (mut tap, src) = AudioTap::new(SR, 2);
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("graticule-test-signal".into())
            .spawn(move || {
                let mut gen = SignalGen::new(kind, SR);
                let start = Instant::now();
                let mut done = 0u64;
                let mut buf: Vec<[f32; 2]> = Vec::with_capacity(4096);
                while !stop2.load(Ordering::Relaxed) {
                    let due = (start.elapsed().as_secs_f64() * SR as f64) as u64;
                    while done + 256 <= due {
                        buf.clear();
                        buf.extend((0..256).map(|_| gen.sample()));
                        let b = &buf;
                        tap.process(256, 2, |ch, i| b[i][ch], 0, |_, _| 0.0);
                        done += 256;
                    }
                    std::thread::sleep(Duration::from_millis(4));
                }
            })
            .ok();
        (Self { stop, thread }, src)
    }
}

impl Drop for TestThread {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Capture {
    // Field order matters: the stream must stop before the keeper thread is joined.
    _stream: cpal::Stream,
    _keeper: Keeper,
    device: String,
    broken: Arc<AtomicBool>,
}

enum Active {
    None,
    Capture(Capture),
    Server(ServerReceiver),
    // Held for its Drop, which stops the generator thread.
    Test(#[allow(dead_code)] TestThread),
}

fn device_name(d: &cpal::Device) -> String {
    d.name().unwrap_or_else(|_| "Unknown device".to_owned())
}

/// Exact name first, then a case-insensitive substring (handy for the command line).
fn find_device(devices: Vec<cpal::Device>, wanted: &str) -> Option<cpal::Device> {
    let names: Vec<String> = devices.iter().map(device_name).collect();
    let lower = wanted.to_lowercase();
    let idx = names.iter().position(|n| n == wanted).or_else(|| names.iter().position(|n| n.to_lowercase().contains(&lower)))?;
    devices.into_iter().nth(idx)
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    tap: Arc<TapCell>,
    last: Arc<AtomicU64>,
    broken: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: cpal::FromSample<T>,
{
    let ch = config.channels.max(1) as usize;
    let used = ch.min(MAX_CHANNELS);
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let frames = data.len() / ch;
            if frames == 0 {
                return;
            }
            last.store(now_ms(), Ordering::Relaxed);
            let _ = tap.try_with(|tap| {
                tap.process(frames, used, |c, i| data[i * ch + c].to_sample::<f32>(), 0, |_, _| 0.0);
            });
        },
        move |_err| broken.store(true, Ordering::Relaxed),
        None,
    )
}

fn open_capture(loopback: bool, wanted: Option<&str>) -> Result<(Capture, Arc<SourceShared>, String), String> {
    let host = cpal::default_host();
    let device = match wanted {
        Some(name) => {
            let list = if loopback { host.output_devices() } else { host.input_devices() };
            let list: Vec<_> = list.map(|l| l.collect()).unwrap_or_default();
            find_device(list, name).ok_or_else(|| format!("Device \"{name}\" not found"))?
        }
        None => if loopback { host.default_output_device() } else { host.default_input_device() }.ok_or_else(|| {
            if loopback {
                "No output device".to_owned()
            } else {
                "No input device".to_owned()
            }
        })?,
    };
    let name = device_name(&device);
    let supported =
        if loopback { device.default_output_config() } else { device.default_input_config() }.map_err(|e| format!("{name}: {e}"))?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let sr = config.sample_rate.0 as f32;
    let channels = (config.channels as usize).clamp(1, MAX_CHANNELS);
    let (tap, src) = AudioTap::new(sr, channels);
    let tap = Arc::new(TapCell::new(tap));
    let last = Arc::new(AtomicU64::new(now_ms()));
    let broken = Arc::new(AtomicBool::new(false));
    let (t, l, b) = (tap.clone(), last.clone(), broken.clone());
    use cpal::SampleFormat as F;
    let stream = match format {
        F::F32 => build_stream::<f32>(&device, &config, t, l, b),
        F::F64 => build_stream::<f64>(&device, &config, t, l, b),
        F::I16 => build_stream::<i16>(&device, &config, t, l, b),
        F::I32 => build_stream::<i32>(&device, &config, t, l, b),
        F::I8 => build_stream::<i8>(&device, &config, t, l, b),
        F::U16 => build_stream::<u16>(&device, &config, t, l, b),
        F::U8 => build_stream::<u8>(&device, &config, t, l, b),
        other => return Err(format!("{name}: unsupported sample format {other}")),
    }
    .map_err(|e| format!("{name}: {e}"))?;
    stream.play().map_err(|e| format!("{name}: {e}"))?;
    let keeper = Keeper::start(tap, last, sr, channels);
    let label = format!("{}: {name}, {:.1} kHz, {} ch", if loopback { "System audio" } else { "Input" }, sr / 1000.0, config.channels);
    Ok((Capture { _stream: stream, _keeper: keeper, device: name, broken }, src, label))
}

#[derive(Default)]
pub struct DeviceLists {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
    pub default_output: Option<String>,
    pub default_input: Option<String>,
    refreshed: Option<Instant>,
}

impl DeviceLists {
    pub fn refresh_if_stale(&mut self) {
        if self.refreshed.map(|t| t.elapsed() > Duration::from_secs(3)).unwrap_or(true) {
            self.refresh();
        }
    }

    pub fn refresh(&mut self) {
        let host = cpal::default_host();
        self.outputs = host.output_devices().map(|d| d.map(|d| device_name(&d)).collect()).unwrap_or_default();
        self.inputs = host.input_devices().map(|d| d.map(|d| device_name(&d)).collect()).unwrap_or_default();
        self.default_output = host.default_output_device().map(|d| device_name(&d));
        self.default_input = host.default_input_device().map(|d| device_name(&d));
        self.refreshed = Some(Instant::now());
    }
}

pub struct Audio {
    active: Active,
    pub src: Arc<SourceShared>,
    pub label: String,
    pub error: Option<String>,
    /// Bumped whenever `src` changes, so the interface can flush its buffers.
    pub generation: u64,
    opened: Option<SourceConfig>,
    last_check: Instant,
    last_attempt: Option<Instant>,
}

impl Audio {
    pub fn new() -> Self {
        let (_tap, src) = AudioTap::new(48_000.0, 2);
        Self {
            active: Active::None,
            src,
            label: "No source".to_owned(),
            error: None,
            generation: 0,
            opened: None,
            last_check: Instant::now(),
            last_attempt: None,
        }
    }

    fn needs_reopen(&self, cfg: &SourceConfig) -> bool {
        let Some(old) = &self.opened else { return true };
        if old.kind != cfg.kind {
            return true;
        }
        match cfg.kind {
            SourceKind::System => old.output_device != cfg.output_device,
            SourceKind::Input => old.input_device != cfg.input_device,
            SourceKind::Server => old.server_port != cfg.server_port || old.server_lan != cfg.server_lan,
            SourceKind::Test => old.test != cfg.test,
        }
    }

    fn open(&mut self, cfg: &SourceConfig) {
        self.active = Active::None;
        self.last_attempt = Some(Instant::now());
        self.opened = Some(cfg.clone());
        let result = match cfg.kind {
            SourceKind::System | SourceKind::Input => {
                let loopback = cfg.kind == SourceKind::System;
                let wanted = if loopback { cfg.output_device.as_deref() } else { cfg.input_device.as_deref() };
                open_capture(loopback, wanted).map(|(c, src, label)| (Active::Capture(c), src, label))
            }
            SourceKind::Server => {
                let rx = ServerReceiver::start(cfg.server_port, cfg.server_lan);
                let src = rx.source.clone();
                match rx.error.clone() {
                    Some(e) => Err(e),
                    None => Ok((Active::Server(rx), src, "Audio Server".to_owned())),
                }
            }
            SourceKind::Test => {
                let (t, src) = TestThread::start(cfg.test);
                Ok((Active::Test(t), src, format!("Test signal: {}", cfg.test.label())))
            }
        };
        match result {
            Ok((active, src, label)) => {
                self.active = active;
                self.src = src;
                self.label = label;
                self.error = None;
            }
            Err(e) => {
                let (_tap, src) = AudioTap::new(48_000.0, 2);
                self.src = src;
                self.label = format!("{} (unavailable)", cfg.kind.label());
                self.error = Some(e);
            }
        }
        self.generation += 1;
    }

    /// Opens, reopens or follows the configured source. Call once per frame.
    pub fn tick(&mut self, cfg: &SourceConfig) {
        if self.needs_reopen(cfg) {
            self.open(cfg);
            return;
        }
        let retry_due = self.last_attempt.map(|t| t.elapsed() > Duration::from_secs(2)).unwrap_or(true);
        match &self.active {
            Active::None => {
                if retry_due {
                    self.open(cfg);
                }
            }
            Active::Capture(c) => {
                if c.broken.load(Ordering::Relaxed) && retry_due {
                    self.open(cfg);
                    return;
                }
                let follows_default = match cfg.kind {
                    SourceKind::System => cfg.output_device.is_none(),
                    _ => cfg.input_device.is_none(),
                };
                if follows_default && self.last_check.elapsed() > Duration::from_secs(2) {
                    self.last_check = Instant::now();
                    let host = cpal::default_host();
                    let current = if cfg.kind == SourceKind::System { host.default_output_device() } else { host.default_input_device() }
                        .map(|d| device_name(&d));
                    if current.is_some_and(|n| n != c.device) {
                        self.open(cfg);
                    }
                }
            }
            Active::Server(rx) => {
                let want = match &cfg.server_stream {
                    None => 0,
                    Some(name) => rx.live_streams().iter().find(|s| &s.name == name).map(|s| s.id).unwrap_or(0),
                };
                rx.selected.store(want, Ordering::Relaxed);
                let streams = rx.live_streams();
                self.label = match streams.len() {
                    0 => format!("Audio Server: waiting for a stream on port {}", cfg.server_port),
                    _ => {
                        let followed = streams.iter().find(|s| s.id == want).or_else(|| streams.iter().max_by_key(|s| s.id));
                        match followed {
                            Some(s) => format!("Audio Server: {} from {}, {:.1} kHz", s.name, s.from.ip(), s.sample_rate / 1000.0),
                            None => "Audio Server".to_owned(),
                        }
                    }
                };
            }
            Active::Test(_) => {}
        }
    }

    pub fn streams(&self) -> Vec<StreamInfo> {
        match &self.active {
            Active::Server(rx) => rx.live_streams(),
            _ => Vec::new(),
        }
    }

    pub fn device(&self) -> Option<&str> {
        match &self.active {
            Active::Capture(c) => Some(&c.device),
            _ => None,
        }
    }

    pub fn restart(&mut self) {
        self.opened = None;
    }
}

/// Prints every device for `--list-devices`.
pub fn list_devices() -> String {
    let mut d = DeviceLists::default();
    d.refresh();
    let mut out = String::new();
    out.push_str("Output devices (system audio capture):\n");
    for n in &d.outputs {
        let def = if Some(n) == d.default_output.as_ref() { "  (default)" } else { "" };
        out.push_str(&format!("  {n}{def}\n"));
    }
    out.push_str("Input devices:\n");
    for n in &d.inputs {
        let def = if Some(n) == d.default_input.as_ref() { "  (default)" } else { "" };
        out.push_str(&format!("  {n}{def}\n"));
    }
    out
}
