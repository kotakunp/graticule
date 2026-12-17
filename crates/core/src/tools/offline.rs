//! Offline file analysis on a background thread: loudness (integrated, range, true peak, maxima),
//! a loudness log, and the long-term average spectrum (usable as a target curve).

use crate::dsp::loudness::{LogEntry, LoudnessMeter, LoudnessShared, LoudnessSnapshot};
use crate::dsp::{Fft, GridMap, WindowKind, GRID_N};
use crate::lock;
use crate::util::{db_to_power, power_to_db};
use atomic_float::AtomicF32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Clone, Debug)]
pub struct FileReport {
    pub path: PathBuf,
    pub name: String,
    pub sample_rate: f32,
    pub channels: usize,
    pub duration_s: f64,
    pub loudness: LoudnessSnapshot,
    pub log: Vec<LogEntry>,
    /// Long-term average spectrum on the analysis grid (dB, no slope).
    pub spectrum: Vec<f32>,
    pub distribution: Vec<(f32, u32)>,
}

pub struct Job {
    pub path: PathBuf,
    pub progress: Arc<AtomicF32>,
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Result<FileReport, String>>>>,
    /// When set, the finished spectrum becomes the current spectrum target curve.
    pub as_target: bool,
}

impl Job {
    pub fn start(path: PathBuf) -> Self {
        Self::start_with(path, false)
    }

    pub fn start_as_target(path: PathBuf) -> Self {
        Self::start_with(path, true)
    }

    fn start_with(path: PathBuf, as_target: bool) -> Self {
        let progress = Arc::new(AtomicF32::new(0.0));
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (p2, c2, r2, path2) = (progress.clone(), cancel.clone(), result.clone(), path.clone());
        let _ = std::thread::Builder::new().name("graticule-analyze".into()).spawn(move || {
            let r = analyze_file(&path2, &p2, &c2);
            *lock(&r2) = Some(r);
        });
        Self { path, progress, cancel, result, as_target }
    }

    pub fn take_result(&self) -> Option<Result<FileReport, String>> {
        lock(&self.result).take()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn analyze_file(path: &Path, progress: &AtomicF32, cancel: &AtomicBool) -> Result<FileReport, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| format!("Unsupported format: {e}"))?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("No audio track")?.clone();
    let sr = track.codec_params.sample_rate.ok_or("Unknown sample rate")? as f32;
    let total_frames = track.codec_params.n_frames;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Unsupported codec: {e}"))?;

    let shared = LoudnessShared::new();
    let mut meter: Option<LoudnessMeter> = None;
    let mut channels = 0usize;
    let mut frames_done = 0u64;
    let fft_size = 8192;
    let hop = fft_size / 2;
    let mut fft = Fft::new(fft_size, WindowKind::Hann);
    let mut map = GridMap::default();
    let mut grid = vec![0.0f32; GRID_N];
    let mut power_sum = vec![0.0f64; GRID_N];
    let mut spectra = 0u64;
    let mut mono: Vec<f32> = Vec::with_capacity(fft_size * 2);
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(format!("Read error: {e}")),
        };
        if packet.track_id() != track.id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Decode error: {e}")),
        };
        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        let need = decoded.capacity() as u64;
        let sb = match &mut sample_buf {
            Some(sb) if sb.capacity() as u64 >= need * ch as u64 => sb,
            _ => {
                sample_buf = Some(SampleBuffer::<f32>::new(need, spec));
                sample_buf.as_mut().unwrap()
            }
        };
        sb.copy_interleaved_ref(decoded);
        let samples = sb.samples();
        if meter.is_none() {
            channels = ch;
            meter = Some(LoudnessMeter::new(sr, ch.min(crate::dsp::loudness::MAX_CHANNELS)));
        }
        let m = meter.as_mut().unwrap();
        for frame in samples.chunks_exact(ch) {
            m.process(frame, true, &shared);
            let (l, r) = crate::tap::downmix(&frame[..frame.len().min(8)]);
            mono.push(0.5 * (l + r));
            if mono.len() >= fft_size {
                fft.run(mono.iter().copied());
                map.map(&fft.power, fft_size, sr, &mut grid);
                for (s, &g) in power_sum.iter_mut().zip(grid.iter()) {
                    *s += db_to_power(g) as f64;
                }
                spectra += 1;
                mono.drain(..hop);
            }
        }
        frames_done += (samples.len() / ch) as u64;
        if let Some(total) = total_frames {
            progress.store((frames_done as f64 / total.max(1) as f64).min(1.0) as f32, Ordering::Relaxed);
        }
    }
    let meter = meter.ok_or("The file contains no audio")?;
    progress.store(1.0, Ordering::Relaxed);
    let spectrum = power_sum.iter().map(|&p| power_to_db((p / spectra.max(1) as f64) as f32)).collect();
    let log = shared.log.latest(crate::dsp::loudness::LOG_CAPACITY);
    Ok(FileReport {
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_path_buf(),
        sample_rate: sr,
        channels,
        duration_s: frames_done as f64 / sr as f64,
        loudness: shared.snapshot(channels),
        log,
        spectrum,
        distribution: meter.short_term_distribution(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyzes_wav_file() {
        let path = std::env::temp_dir().join("graticule-offline-test.wav");
        let sr = 48_000.0;
        let amp = 10f32.powf(-23.0 / 20.0);
        crate::tools::recorder::write_wav(
            &path,
            sr,
            (0..(sr as usize * 10)).map(|i| {
                let x = amp * (2.0 * std::f32::consts::PI * 997.0 * i as f32 / sr).sin();
                [x, x]
            }),
        )
        .unwrap();
        let r = analyze_file(&path, &AtomicF32::new(0.0), &AtomicBool::new(false)).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!((r.loudness.integrated + 23.0).abs() < 0.15, "{}", r.loudness.integrated);
        assert!((r.duration_s - 10.0).abs() < 0.01);
        let peak = crate::dsp::grid_sample(&r.spectrum, 997.0);
        assert!(peak > -30.0, "spectrum peak {peak}");
    }

    #[test]
    fn dropping_a_job_requests_cancellation() {
        let path = std::env::temp_dir().join("graticule-job-cancel-does-not-exist.wav");
        let job = Job::start_as_target(path);
        assert!(job.as_target);
        let cancel = job.cancel.clone();
        drop(job);
        assert!(cancel.load(Ordering::Relaxed));
    }
}
