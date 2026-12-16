//! Audio capture: a rolling clip buffer of the last N seconds (save or drag out at any time) and
//! continuous recording to a WAV file on a background thread.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::thread::JoinHandle;

const CHUNK: usize = 4096;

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
    let base = dirs::audio_dir()
        .or_else(dirs::document_dir)
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir);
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
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sr.round() as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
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
            writer: None,
            recorded_frames: 0,
            dropped: 0,
            last_error: None,
            last_saved: None,
        }
    }

    pub fn configure(&mut self, enabled: bool, seconds: f32, sr: f32) {
        let seconds = seconds.clamp(1.0, 600.0);
        if enabled != self.enabled || seconds != self.clip_seconds || sr != self.sample_rate {
            self.enabled = enabled;
            self.clip_seconds = seconds;
            self.sample_rate = sr;
            self.clip = if enabled { vec![[0.0; 2]; (seconds * sr) as usize] } else { Vec::new() };
            self.clip_write = 0;
            self.clip_filled = 0;
        }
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

    /// Writes the newest `seconds` of the clip buffer to a WAV file.
    pub fn save_clip(&mut self, seconds: f32, path: PathBuf) -> Result<PathBuf, String> {
        if self.clip.is_empty() || self.clip_filled == 0 {
            return Err("The clip buffer is empty".into());
        }
        let n = ((seconds * self.sample_rate) as usize).min(self.clip_filled);
        let len = self.clip.len();
        let start = (self.clip_write + len - n) % len;
        let clip = &self.clip;
        write_wav(&path, self.sample_rate, (0..n).map(|i| clip[(start + i) % len]))?;
        self.last_saved = Some(path.clone());
        Ok(path)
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
