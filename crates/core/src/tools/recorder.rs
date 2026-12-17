//! Audio capture: a rolling clip buffer of the last N seconds (save or drag out at any time) and
//! continuous recording to a WAV file on a background thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const CHUNK: usize = 4096;
const CLIP_RESIZE_DEBOUNCE: Duration = Duration::from_millis(250);

/// A background WAV export started by [`Recorder::save_clip`].
pub struct ClipExport {
    pub path: PathBuf,
    rx: Mutex<Receiver<Result<PathBuf, String>>>,
}

impl ClipExport {
    /// Returns the export result once the writer thread has finished.
    pub fn try_take(&mut self) -> Option<Result<PathBuf, String>> {
        let rx = crate::lock(&self.rx);
        match rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Export thread stopped".into())),
        }
    }

    /// Blocks until the export is finished (used before starting an OS file drag).
    pub fn wait(self) -> Result<PathBuf, String> {
        let rx = crate::lock(&self.rx);
        rx.recv().unwrap_or_else(|_| Err("Export thread stopped".into()))
    }
}

struct Writer {
    tx: Sender<Vec<[f32; 2]>>,
    pending: Vec<[f32; 2]>,
    handle: JoinHandle<Result<PathBuf, String>>,
    path: PathBuf,
}

pub struct Recorder {
    clip: Vec<[f32; 2]>,
    clip_write: usize,
    clip_filled: usize,
    pub clip_seconds: f32,
    pub sample_rate: f32,
    enabled: bool,
    pending_seconds: Option<f32>,
    pending_since: Option<Instant>,
    writer: Option<Writer>,
    pub recorded_frames: u64,
    pub dropped: u64,
    pub last_error: Option<String>,
    pub last_saved: Option<PathBuf>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self::new()
    }
}

/// Default folder for recordings and exports.
pub fn output_dir() -> PathBuf {
    let base = dirs::audio_dir().or_else(dirs::document_dir).or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
    base.join("Graticule")
}

pub fn timestamped(prefix: &str, ext: &str) -> PathBuf {
    let now = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    output_dir().join(format!("{prefix} {now}.{ext}"))
}

pub fn write_wav(path: &Path, sr: f32, frames: impl Iterator<Item = [f32; 2]>) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let spec =
        hound::WavSpec { channels: 2, sample_rate: sr.round() as u32, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for f in frames {
        w.write_sample(f[0]).map_err(|e| e.to_string())?;
        w.write_sample(f[1]).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

impl Recorder {
    pub fn new() -> Self {
        Self {
            clip: Vec::new(),
            clip_write: 0,
            clip_filled: 0,
            clip_seconds: 30.0,
            sample_rate: 48_000.0,
            enabled: false,
            pending_seconds: None,
            pending_since: None,
            writer: None,
            recorded_frames: 0,
            dropped: 0,
            last_error: None,
            last_saved: None,
        }
    }

    pub fn configure(&mut self, enabled: bool, seconds: f32, sr: f32) {
        self.configure_at(enabled, seconds, sr, Instant::now());
    }

    fn configure_at(&mut self, enabled: bool, seconds: f32, sr: f32, now: Instant) {
        let seconds = seconds.clamp(1.0, 600.0);
        if enabled != self.enabled || sr != self.sample_rate {
            self.enabled = enabled;
            self.sample_rate = sr;
            self.clip_seconds = seconds;
            self.pending_seconds = None;
            self.pending_since = None;
            self.allocate_clip(enabled);
            return;
        }
        if !enabled {
            self.clip_seconds = seconds;
            self.pending_seconds = None;
            self.pending_since = None;
            return;
        }
        if seconds == self.clip_seconds {
            self.pending_seconds = None;
            self.pending_since = None;
            return;
        }
        match (self.pending_seconds, self.pending_since) {
            (Some(pending), Some(since)) if (pending - seconds).abs() < 0.0001 => {
                if now.saturating_duration_since(since) >= CLIP_RESIZE_DEBOUNCE {
                    self.clip_seconds = seconds;
                    self.allocate_clip(true);
                    self.pending_seconds = None;
                    self.pending_since = None;
                }
            }
            _ => {
                self.pending_seconds = Some(seconds);
                self.pending_since = Some(now);
            }
        }
    }

    fn allocate_clip(&mut self, enabled: bool) {
        self.clip = if enabled { vec![[0.0; 2]; (self.clip_seconds * self.sample_rate) as usize] } else { Vec::new() };
        self.clip_write = 0;
        self.clip_filled = 0;
    }

    #[inline]
    pub fn push(&mut self, f: [f32; 2]) {
        if !self.clip.is_empty() {
            self.clip[self.clip_write] = f;
            self.clip_write = (self.clip_write + 1) % self.clip.len();
            self.clip_filled = (self.clip_filled + 1).min(self.clip.len());
        }
        if let Some(w) = &mut self.writer {
            w.pending.push(f);
            self.recorded_frames += 1;
            if w.pending.len() >= CHUNK {
                let chunk = std::mem::replace(&mut w.pending, Vec::with_capacity(CHUNK));
                if w.tx.send(chunk).is_err() {
                    self.dropped += CHUNK as u64;
                }
            }
        }
    }

    pub fn clip_available_s(&self) -> f32 {
        self.clip_filled as f32 / self.sample_rate
    }

    pub fn is_recording(&self) -> bool {
        self.writer.is_some()
    }

    pub fn recording_path(&self) -> Option<&Path> {
        self.writer.as_ref().map(|w| w.path.as_path())
    }

    /// Starts writing the newest `seconds` of the clip buffer to a WAV file on a background
    /// thread. The audio is copied before returning, so recording can continue immediately.
    pub fn save_clip(&mut self, seconds: f32, path: PathBuf) -> Result<ClipExport, String> {
        if self.clip.is_empty() || self.clip_filled == 0 {
            return Err("The clip buffer is empty".into());
        }
        let n = ((seconds.max(0.0) * self.sample_rate) as usize).min(self.clip_filled);
        if n == 0 {
            return Err("The clip buffer is empty".into());
        }
        let len = self.clip.len();
        let start = (self.clip_write + len - n) % len;
        let mut snapshot = Vec::with_capacity(n);
        for i in 0..n {
            snapshot.push(self.clip[(start + i) % len]);
        }
        let sr = self.sample_rate;
        let path2 = path.clone();
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("graticule-clip".into())
            .spawn(move || {
                let result = write_wav(&path2, sr, snapshot.into_iter());
                if result.is_err() {
                    let _ = std::fs::remove_file(&path2);
                }
                let _ = tx.send(result.map(|()| path2));
            })
            .map_err(|e| format!("Could not start export: {e}"))?;
        Ok(ClipExport { path, rx: Mutex::new(rx) })
    }

    pub fn start_recording(&mut self) {
        if self.writer.is_some() {
            return;
        }
        let path = timestamped("Recording", "wav");
        let (tx, rx) = channel::<Vec<[f32; 2]>>();
        let sr = self.sample_rate;
        let p2 = path.clone();
        let handle = std::thread::spawn(move || -> Result<PathBuf, String> {
            if let Some(dir) = p2.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: sr.round() as u32,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            };
            let mut w = hound::WavWriter::create(&p2, spec).map_err(|e| e.to_string())?;
            // Ends when the sender is dropped by stop_recording().
            for chunk in rx {
                for f in chunk {
                    w.write_sample(f[0]).map_err(|e| e.to_string())?;
                    w.write_sample(f[1]).map_err(|e| e.to_string())?;
                }
            }
            w.finalize().map_err(|e| e.to_string())?;
            Ok(p2)
        });
        self.recorded_frames = 0;
        self.dropped = 0;
        self.writer = Some(Writer { tx, pending: Vec::with_capacity(CHUNK), handle, path });
    }

    pub fn stop_recording(&mut self) -> Option<PathBuf> {
        let w = self.writer.take()?;
        if !w.pending.is_empty() {
            let _ = w.tx.send(w.pending);
        }
        drop(w.tx);
        match w.handle.join() {
            Ok(Ok(path)) => {
                self.last_saved = Some(path.clone());
                Some(path)
            }
            Ok(Err(e)) => {
                self.last_error = Some(e);
                None
            }
            Err(_) => {
                self.last_error = Some("Recording thread panicked".into());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_resize_is_debounced_but_enable_is_immediate() {
        let mut rec = Recorder::new();
        let t0 = Instant::now();
        rec.configure_at(true, 10.0, 48_000.0, t0);
        assert_eq!(rec.clip.len(), 480_000);
        rec.push([0.25, -0.25]);
        assert_eq!(rec.clip_filled, 1);

        // Dragging the length slider must not reallocate until it settles for 250 ms.
        rec.configure_at(true, 12.0, 48_000.0, t0 + Duration::from_millis(50));
        rec.configure_at(true, 20.0, 48_000.0, t0 + Duration::from_millis(100));
        rec.configure_at(true, 20.0, 48_000.0, t0 + Duration::from_millis(300));
        assert_eq!(rec.clip_seconds, 10.0);
        assert_eq!(rec.clip.len(), 480_000);
        assert_eq!(rec.clip_filled, 1);
        rec.configure_at(true, 20.0, 48_000.0, t0 + Duration::from_millis(400));
        assert_eq!(rec.clip_seconds, 20.0);
        assert_eq!(rec.clip.len(), 960_000);
        assert_eq!(rec.clip_filled, 0);

        // Enabling/disabling and sample-rate changes apply immediately.
        rec.configure_at(false, 20.0, 48_000.0, t0 + Duration::from_millis(410));
        assert!(rec.clip.is_empty());
        rec.configure_at(true, 5.0, 44_100.0, t0 + Duration::from_millis(420));
        assert_eq!(rec.clip_seconds, 5.0);
        assert_eq!(rec.sample_rate, 44_100.0);
        assert_eq!(rec.clip.len(), (5.0 * 44_100.0) as usize);
    }

    #[test]
    fn save_clip_exports_snapshot_asynchronously() {
        let mut rec = Recorder::new();
        rec.configure_at(true, 2.0, 8_000.0, Instant::now());
        for i in 0..100 {
            rec.push([i as f32 / 100.0, 0.0]);
        }
        let path = std::env::temp_dir().join(format!("graticule-clip-export-{}.wav", std::process::id()));
        let export = rec.save_clip(0.01, path.clone()).unwrap();
        // Audio written after starting the export must not leak into the snapshot.
        rec.push([1.0, 1.0]);
        let result = export.wait().unwrap();
        assert_eq!(result, path);
        let mut reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().sample_rate, 8_000);
        assert_eq!(reader.spec().channels, 2);
        let samples: Vec<f32> = reader.samples::<f32>().map(|s| s.unwrap()).collect();
        assert_eq!(samples.len(), 160); // 80 frames at 8 kHz = 10 ms
        assert!((samples[0] - 0.20).abs() < 1e-6);
        assert!((samples[158] - 0.99).abs() < 1e-6);
        let _ = std::fs::remove_file(&path);
    }
}
