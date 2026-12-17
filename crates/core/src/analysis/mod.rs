//! GUI-side analysis. The tap streams raw frames through a ring buffer and every visual analysis
//! happens here, only for the modules that are currently visible.

pub mod meters;
pub mod scope;
pub mod spectrogram;
pub mod spectrum;
pub mod stereo;
pub mod waveform;

use crate::dsp::{PitchEstimate, Yin};
use crate::registry::{self, PeerShared};
use crate::settings::{ModuleKind, Signal, VizSettings};
use crate::tap::{Frame, SourceShared};
use crate::tools::recorder::Recorder;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

pub const HISTORY_LEN: usize = 1 << 18;
const HISTORY_MASK: usize = HISTORY_LEN - 1;

/// Circular buffer of the most recent frames (main and sidechain).
pub struct History {
    main: Vec<[f32; 2]>,
    aux: Vec<[f32; 2]>,
    write: usize,
    /// Absolute index of the next frame to be written.
    pub total: u64,
}

impl History {
    fn new() -> Self {
        Self { main: vec![[0.0; 2]; HISTORY_LEN], aux: vec![[0.0; 2]; HISTORY_LEN], write: 0, total: 0 }
    }

    #[inline]
    fn push(&mut self, f: Frame) {
        self.main[self.write] = [f[0], f[1]];
        self.aux[self.write] = [f[2], f[3]];
        self.write = (self.write + 1) & HISTORY_MASK;
        self.total += 1;
    }

    #[inline]
    fn start(&self, n: usize, offset: usize) -> (usize, usize) {
        let n = n.min(HISTORY_LEN);
        let offset = offset.min(HISTORY_LEN - n);
        (self.write + 2 * HISTORY_LEN - offset - n, n)
    }

    /// `n` main frames, oldest first, ending `offset` frames before the newest.
    pub fn frames(&self, n: usize, offset: usize) -> impl Iterator<Item = [f32; 2]> + '_ {
        let (s, n) = self.start(n, offset);
        (0..n).map(move |i| self.main[(s + i) & HISTORY_MASK])
    }

    pub fn aux_frames(&self, n: usize, offset: usize) -> impl Iterator<Item = [f32; 2]> + '_ {
        let (s, n) = self.start(n, offset);
        (0..n).map(move |i| self.aux[(s + i) & HISTORY_MASK])
    }

    pub fn signal(&self, sig: Signal, n: usize, offset: usize) -> impl Iterator<Item = f32> + '_ {
        self.frames(n, offset).map(move |f| sig.sample(f))
    }

    pub fn aux_signal(&self, sig: Signal, n: usize, offset: usize) -> impl Iterator<Item = f32> + '_ {
        self.aux_frames(n, offset).map(move |f| sig.sample(f))
    }

    /// Frame `offset` frames before the newest.
    #[inline]
    pub fn at(&self, offset: usize) -> [f32; 2] {
        self.main[(self.write + 2 * HISTORY_LEN - 1 - offset.min(HISTORY_LEN - 1)) & HISTORY_MASK]
    }

    #[inline]
    pub fn aux_at(&self, offset: usize) -> [f32; 2] {
        self.aux[(self.write + 2 * HISTORY_LEN - 1 - offset.min(HISTORY_LEN - 1)) & HISTORY_MASK]
    }
}

/// Shared pitch detector (tuner and pitch-tracking oscilloscope).
pub struct Pitch {
    yin: Yin,
    pub estimate: Option<PitchEstimate>,
    recent: VecDeque<f32>,
    /// Median-filtered frequency.
    pub freq: Option<f32>,
    pub signal: Signal,
    sr: f32,
}

impl Pitch {
    fn new() -> Self {
        Self { yin: Yin::new(4096), estimate: None, recent: VecDeque::new(), freq: None, signal: Signal::Mid, sr: 0.0 }
    }

    fn update(&mut self, h: &History, sr: f32, signal: Signal) {
        if self.sr != sr {
            self.sr = sr;
            self.yin = Yin::new(((sr * 0.085) as usize).next_power_of_two());
        }
        self.signal = signal;
        let n = self.yin.len();
        self.estimate = self.yin.detect(h.signal(signal, n, 0), sr, 25.0, 4200.0);
        match self.estimate {
            Some(e) if e.confidence > 0.5 => {
                // Restart the median when the pitch jumps by more than a semitone.
                if let Some(&last) = self.recent.back() {
                    if (e.freq / last).log2().abs() > 1.0 / 12.0 {
                        self.recent.clear();
                    }
                }
                self.recent.push_back(e.freq);
                while self.recent.len() > 5 {
                    self.recent.pop_front();
                }
                let mut v: Vec<f32> = self.recent.iter().copied().collect();
                v.sort_by(f32::total_cmp);
                self.freq = Some(v[v.len() / 2]);
            }
            _ => {
                self.recent.clear();
                self.freq = None;
            }
        }
    }
}

/// A live instance shown as an overlay.
pub struct PeerView {
    pub peer: Arc<PeerShared>,
    pub name: String,
    pub color: ecolor::Color32,
    pub enabled: bool,
}

#[derive(Default, Clone, Copy)]
pub struct PerfStats {
    pub analysis_ms: f32,
    pub frame_ms: f32,
    pub fps: f32,
    pub frames_per_update: usize,
    pub dropped: u64,
}

pub struct Analyzer {
    pub history: History,
    pub spectrum: spectrum::SpectrumAnalyzer,
    pub spectrogram: spectrogram::SpectrogramAnalyzer,
    pub waveform: waveform::WaveformAnalyzer,
    pub scope: scope::ScopeAnalyzer,
    pub stereo: stereo::StereoAnalyzer,
    pub levels: meters::Levels,
    pub vu: meters::VuMeters,
    pub tuner: meters::Tuner,
    pub pitch: Pitch,
    pub recorder: Recorder,
    pub peers: Vec<PeerView>,
    pub own_peer: Option<u64>,
    pub sample_rate: f32,
    pub channels: usize,
    pub perf: PerfStats,
    pub idle: bool,
    idle_time: f32,
    last_blocks: u64,
    peer_scan: f32,
    last_update: Option<Instant>,
    /// Frames received but not yet shown (smooth motion).
    pending: VecDeque<Frame>,
    /// Recent largest delivery, which sets how much audio to keep in reserve.
    burst: f32,
    pace_acc: f64,
    scratch: Vec<Frame>,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        Self {
            history: History::new(),
            spectrum: spectrum::SpectrumAnalyzer::new(),
            spectrogram: spectrogram::SpectrogramAnalyzer::new(),
            waveform: waveform::WaveformAnalyzer::new(),
            scope: scope::ScopeAnalyzer::new(),
            stereo: stereo::StereoAnalyzer::new(),
            levels: meters::Levels::new(),
            vu: meters::VuMeters::new(48_000.0),
            tuner: meters::Tuner::new(),
            pitch: Pitch::new(),
            recorder: Recorder::new(),
            peers: Vec::new(),
            own_peer: None,
            sample_rate: 48_000.0,
            channels: 2,
            perf: PerfStats::default(),
            idle: false,
            idle_time: 0.0,
            last_blocks: 0,
            peer_scan: 1.0,
            last_update: None,
            pending: VecDeque::new(),
            burst: 0.0,
            pace_acc: 0.0,
            scratch: Vec::new(),
        }
    }

    /// Discards frames that were queued while the window was closed.
    pub fn flush(&mut self, source: &SourceShared) {
        let mut c = crate::lock(&source.frames);
        let n = c.slots();
        if let Ok(chunk) = c.read_chunk(n) {
            chunk.commit_all();
        }
        drop(c);
        self.pending.clear();
        self.burst = 0.0;
        self.last_update = None;
    }

    fn scan_peers(&mut self) {
        let live = registry::peers();
        self.peers.retain(|p| live.iter().any(|l| l.id == p.peer.id));
        for p in live {
            if Some(p.id) == self.own_peer {
                continue;
            }
            if let Some(v) = self.peers.iter_mut().find(|v| v.peer.id == p.id) {
                v.name = p.name();
                v.color = p.color();
            } else {
                self.peers.push(PeerView { name: p.name(), color: p.color(), enabled: true, peer: p });
            }
        }
    }

    pub fn active_peers(&self) -> impl Iterator<Item = &PeerView> {
        self.peers.iter().filter(|p| p.enabled && p.peer.is_active())
    }

    /// Drains new audio and updates the analyses of the visible, non-frozen modules.
    pub fn update(&mut self, source: &SourceShared, s: &VizSettings, visible: &[ModuleKind], frozen: &[ModuleKind]) {
        let t0 = Instant::now();
        let dt = self.last_update.map(|t| (t0 - t).as_secs_f32()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.25);
        if let Some(t) = self.last_update {
            let ms = (t0 - t).as_secs_f32() * 1000.0;
            self.perf.frame_ms += (ms - self.perf.frame_ms) * 0.1;
            self.perf.fps = 1000.0 / self.perf.frame_ms.max(0.01);
        }
        self.last_update = Some(t0);

        let sr = source.sample_rate();
        if sr != self.sample_rate {
            self.sample_rate = sr;
            self.vu = meters::VuMeters::new(sr);
        }
        self.channels = source.channels();
        let show = |m: ModuleKind| visible.contains(&m) && !frozen.contains(&m);
        let need_wave = show(ModuleKind::Waveform);
        let need_vu = show(ModuleKind::Vu);
        let need_levels = show(ModuleKind::Loudness) || show(ModuleKind::Vu);

        self.peer_scan += dt;
        if self.peer_scan > 0.5 {
            self.peer_scan = 0.0;
            self.scan_peers();
        }

        self.waveform.configure(&s.waveform, sr);
        self.recorder.configure(s.general.clip_buffer, s.general.clip_seconds, sr);
        let transport = &source.transport;
        let mut arrived = 0usize;
        {
            let mut consumer = crate::lock(&source.frames);
            let available = consumer.slots();
            if let Ok(chunk) = consumer.read_chunk(available) {
                let (a, b) = chunk.as_slices();
                self.pending.extend(a.iter().chain(b.iter()).copied());
                arrived = available;
                chunk.commit_all();
            }
        }
        let take = if s.general.smooth_motion {
            pace(&mut self.burst, &mut self.pace_acc, arrived, self.pending.len(), sr, dt)
        } else {
            self.pending.len()
        };
        let mut frames = std::mem::take(&mut self.scratch);
        frames.clear();
        frames.extend(self.pending.drain(..take.min(self.pending.len())));
        for &f in frames.iter() {
            let index = self.history.total;
            self.history.push(f);
            self.recorder.push([f[0], f[1]]);
            if need_wave {
                let beat = if s.waveform.loop_mode || s.waveform.timecode != crate::settings::Timecode::Off {
                    transport.beat_at(index, sr)
                } else {
                    None
                };
                self.waveform.push(&s.waveform, [f[0], f[1]], index, beat);
            }
            if need_vu {
                self.vu.push([f[0], f[1]]);
            }
            if need_levels {
                self.levels.push([f[0], f[1]]);
            }
        }
        let mut new_frames = frames.len();
        self.scratch = frames;

        // Feed silence when the host stops calling process() (bypass, or a stopped transport in
        // some hosts) so displays decay instead of freezing on the last block.
        let blocks = source.blocks.load(Ordering::Relaxed);
        if arrived == 0 && self.pending.is_empty() && new_frames == 0 && blocks == self.last_blocks {
            self.idle_time += dt;
            if self.idle_time > 0.3 {
                self.idle = true;
                let n = (sr * dt) as usize;
                for _ in 0..n {
                    let index = self.history.total;
                    self.history.push([0.0; 4]);
                    if need_wave {
                        self.waveform.push(&s.waveform, [0.0; 2], index, None);
                    }
                    if need_vu {
                        self.vu.push([0.0; 2]);
                    }
                    if need_levels {
                        self.levels.push([0.0; 2]);
                    }
                }
                new_frames = n;
            }
        } else {
            self.idle_time = 0.0;
            self.idle = false;
        }
        self.last_blocks = blocks;
        self.perf.frames_per_update = new_frames;
        self.perf.dropped = source.dropped.load(Ordering::Relaxed);
        let has_sc = source.has_sidechain.load(Ordering::Relaxed);

        let need_pitch = (show(ModuleKind::Tuner))
            || (show(ModuleKind::Oscilloscope) && (s.scope.trigger == crate::settings::Trigger::Pitch || s.scope.show_pitch));
        if need_pitch {
            let sig = if show(ModuleKind::Tuner) { s.tuner.signal } else { s.scope.channels.primary() };
            self.pitch.update(&self.history, sr, sig);
        }
        if need_levels {
            self.levels.update(&self.history, source, &s.loudness, sr, dt);
        }
        if need_vu {
            self.vu.update(&s.vu, dt);
        }
        if show(ModuleKind::Tuner) {
            self.tuner.update(&self.pitch, &s.tuner, dt);
        }
        if show(ModuleKind::Spectrum) {
            let peers: Vec<&PeerView> = if s.spectrum.instance_overlay {
                self.peers.iter().filter(|p| p.enabled && p.peer.is_active()).collect()
            } else {
                Vec::new()
            };
            self.spectrum.update(&self.history, &s.spectrum, sr, dt, has_sc && s.spectrum.sidechain_overlay, &peers);
        }
        if show(ModuleKind::Spectrogram) {
            self.spectrogram.update(&self.history, new_frames, &s.spectrogram, sr);
        }
        if show(ModuleKind::Oscilloscope) {
            let peers: Vec<&PeerView> =
                if s.scope.instance_layers { self.peers.iter().filter(|p| p.enabled && p.peer.is_active()).collect() } else { Vec::new() };
            self.scope.update(&self.history, &s.scope, sr, transport, &self.pitch, has_sc && s.scope.sidechain_layer, &peers);
        }
        if show(ModuleKind::Stereometer) {
            self.stereo.update(&self.history, &s.stereo, sr, dt);
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.perf.analysis_ms += (ms - self.perf.analysis_ms) * 0.1;
    }
}

/// How many frames to show this frame. Audio arrives in bursts (one host or driver block at a
/// time), so showing it as it lands makes scrolling displays lurch. Instead, frames are released
/// at the sample rate, keeping about one burst in reserve; the reserve is steered gently back to
/// its target and skipped entirely after a long stall.
fn pace(burst: &mut f32, acc: &mut f64, arrived: usize, backlog: usize, sr: f32, dt: f32) -> usize {
    *burst = (*burst * 0.985).max(arrived as f32);
    let target = (*burst * 1.25).clamp(sr * 0.002, sr * 0.12);
    let backlog_f = backlog as f32;
    if backlog_f > target * 2.0 + sr * 0.15 {
        *acc = 0.0;
        return (backlog_f - target) as usize;
    }
    *acc += (sr * dt + (backlog_f - target) * 0.08).max(0.0) as f64;
    let n = (acc.floor() as usize).min(backlog);
    *acc -= n as f64;
    if n == backlog {
        *acc = acc.min(1.0);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tap::AudioTap;

    fn feed(tap: &mut AudioTap, an: &mut Analyzer, src: &SourceShared, settings: &VizSettings, frozen: &[ModuleKind]) {
        tap.process(4096, 2, |_, i| (std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin() * 0.5, 0, |_, _| 0.0);
        an.update(src, settings, &[ModuleKind::Spectrogram, ModuleKind::Loudness], frozen);
    }

    #[test]
    fn frozen_modules_do_not_update_until_unfrozen() {
        let (mut tap, src) = AudioTap::new(48_000.0, 2);
        let settings = VizSettings::default();
        let mut an = Analyzer::new();
        let both = [ModuleKind::Spectrogram, ModuleKind::Loudness];

        feed(&mut tap, &mut an, &src, &settings, &both);
        assert_eq!(an.spectrogram.produced(), 0);
        assert_eq!(an.spectrogram.filled, 0);
        assert_eq!(an.levels.peak_db[0], -200.0);
        assert_eq!(an.levels.rms_db[0], -200.0);

        feed(&mut tap, &mut an, &src, &settings, &both);
        assert_eq!(an.spectrogram.produced(), 0);
        assert_eq!(an.levels.peak_db[0], -200.0);

        feed(&mut tap, &mut an, &src, &settings, &[]);
        assert!(an.spectrogram.produced() > 0);
        assert!(an.levels.peak_db[0] > -200.0);
        assert!(an.levels.rms_db[0] > -200.0);
    }

    #[test]
    fn pacing_spreads_bursts_evenly() {
        // 1024-frame blocks every ~21 ms, drawn at 144 fps.
        let (sr, dt) = (48_000.0f32, 1.0 / 144.0);
        let (mut burst, mut acc, mut backlog) = (0.0, 0.0, 0usize);
        let mut produced = 0.0f32;
        let mut shown = Vec::new();
        for _ in 0..2000 {
            produced += sr * dt;
            let mut arrived = 0;
            while produced >= 1024.0 {
                produced -= 1024.0;
                arrived += 1024;
            }
            backlog += arrived;
            let n = pace(&mut burst, &mut acc, arrived, backlog, sr, dt);
            backlog -= n;
            shown.push(n);
        }
        let tail = &shown[1000..];
        let per_frame = sr * dt;
        assert!(tail.iter().all(|&n| (n as f32 - per_frame).abs() < per_frame * 0.25), "{:?}", &tail[..20]);
        assert!(backlog < 4096, "backlog {backlog}");
    }
}
