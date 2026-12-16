//! GUI-thread analysis. The audio thread streams raw stereo frames through a ring buffer; all
//! visual analysis happens here so the audio thread stays cheap.

use crate::settings::{MainView, Signal, VizSettings};
use crate::SharedState;
use nih_plug_egui::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub const HISTORY_LEN: usize = 1 << 17;
const HISTORY_MASK: usize = HISTORY_LEN - 1;
pub const WAVE_COLS: usize = 1024;
pub const SPEC_COLS: usize = 640;
pub const SPEC_ROWS: usize = 320;
pub const FREQ_MIN: f32 = 20.0;
pub const FREQ_MAX: f32 = 20_000.0;
const SPECTRUM_PEAK_FALL_DB_PER_S: f32 = 3.0;
const LOUDNESS_HISTORY_RATE: f32 = 10.0;
const LOUDNESS_HISTORY_MAX: usize = 6000;

#[inline]
pub fn gain_to_db(gain: f32) -> f32 {
    20.0 * gain.max(1e-7).log10()
}

/// Circular buffer of the most recent stereo frames.
pub struct History {
    buf: Vec<[f32; 2]>,
    write: usize,
}

impl History {
    fn new() -> Self {
        Self {
            buf: vec![[0.0; 2]; HISTORY_LEN],
            write: 0,
        }
    }

    #[inline]
    fn push(&mut self, frame: [f32; 2]) {
        self.buf[self.write] = frame;
        self.write = (self.write + 1) & HISTORY_MASK;
    }

    /// Iterates `n` frames, oldest first, ending `offset` frames before the newest frame.
    pub fn iter_range(&self, n: usize, offset: usize) -> impl Iterator<Item = [f32; 2]> + '_ {
        let n = n.min(HISTORY_LEN);
        let offset = offset.min(HISTORY_LEN - n);
        let start = self.write + 2 * HISTORY_LEN - offset - n;
        (0..n).map(move |i| self.buf[(start + i) & HISTORY_MASK])
    }
}

/// Windowed FFT producing a tilted dB magnitude spectrum.
struct FftFrame {
    size: usize,
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    norm: f32,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl FftFrame {
    fn new(size: usize) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(size);
        let window: Vec<f32> = (0..size)
            .map(|i| {
                0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos()
            })
            .collect();
        let norm = 2.0 / window.iter().sum::<f32>();
        Self {
            size,
            input: vec![0.0; size],
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            norm,
        }
    }

    fn analyze(
        &mut self,
        history: &History,
        offset: usize,
        signal: Signal,
        sample_rate: f32,
        slope_db_per_oct: f32,
        out: &mut Vec<f32>,
    ) {
        for (i, frame) in history.iter_range(self.size, offset).enumerate() {
            self.input[i] = signal.sample(frame) * self.window[i];
        }
        let _ = self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch);

        out.resize(self.output.len(), -160.0);
        let bin_hz = sample_rate / self.size as f32;
        for (k, c) in self.output.iter().enumerate() {
            let mut db = gain_to_db(c.norm() * self.norm);
            if k > 0 {
                db += slope_db_per_oct * (k as f32 * bin_hz / 1000.0).log2();
            }
            out[k] = db;
        }
    }
}

/// Samples a per-bin dB spectrum over a frequency band: the max of the covered bins, or a
/// Catmull-Rom interpolation when the band is narrower than one bin.
pub fn sample_band(db: &[f32], bin_hz: f32, f_lo: f32, f_hi: f32) -> f32 {
    if db.is_empty() {
        return -160.0;
    }
    let last = db.len() - 1;
    let lo = f_lo / bin_hz;
    let hi = f_hi / bin_hz;
    let a = lo.ceil().max(0.0) as usize;
    let b = (hi.floor().max(0.0) as usize).min(last);
    if b >= a && a <= last {
        return db[a..=b].iter().fold(f32::MIN, |m, &v| m.max(v));
    }
    let c = ((lo + hi) * 0.5).clamp(0.0, last as f32);
    let i = c.floor() as usize;
    let t = c - i as f32;
    let p0 = db[i.saturating_sub(1)];
    let p1 = db[i];
    let p2 = db[(i + 1).min(last)];
    let p3 = db[(i + 2).min(last)];
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

pub struct Spectrum {
    fft: FftFrame,
    scratch: Vec<f32>,
    signals: Vec<Signal>,
    pub curves: Vec<Vec<f32>>,
    pub peaks: Vec<Vec<f32>>,
}

impl Spectrum {
    fn new() -> Self {
        Self {
            fft: FftFrame::new(8192),
            scratch: Vec::new(),
            signals: Vec::new(),
            curves: Vec::new(),
            peaks: Vec::new(),
        }
    }

    pub fn fft_size(&self) -> usize {
        self.fft.size
    }

    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }

    pub fn reset_peaks(&mut self) {
        self.peaks.clear();
    }

    fn update(&mut self, history: &History, s: &VizSettings, sample_rate: f32, dt: f32) {
        let size = s.fft_size.clamp(1024, 32768).next_power_of_two();
        if self.fft.size != size {
            self.fft = FftFrame::new(size);
            self.curves.clear();
            self.peaks.clear();
        }
        let signals = s.spectrum_channels.signals();
        if self.signals != signals {
            self.signals = signals.to_vec();
            self.curves.clear();
            self.peaks.clear();
        }
        self.curves.resize_with(signals.len(), Vec::new);
        self.peaks.resize_with(signals.len(), Vec::new);

        let fall = s.spectrum_decay_db_per_s * dt;
        let peak_fall = SPECTRUM_PEAK_FALL_DB_PER_S * dt;
        for (ci, &signal) in signals.iter().enumerate() {
            self.fft.analyze(
                history,
                0,
                signal,
                sample_rate,
                s.slope_db_per_oct,
                &mut self.scratch,
            );
            let curve = &mut self.curves[ci];
            if curve.len() != self.scratch.len() {
                curve.clone_from(&self.scratch);
            } else {
                for (c, &new) in curve.iter_mut().zip(&self.scratch) {
                    *c = if new > *c { new } else { (*c - fall).max(new) };
                }
            }
            let peaks = &mut self.peaks[ci];
            if peaks.len() != curve.len() {
                peaks.clone_from(curve);
            } else {
                for (p, &c) in peaks.iter_mut().zip(curve.iter()) {
                    *p = if c > *p { c } else { (*p - peak_fall).max(c) };
                }
            }
        }
    }
}

pub fn colormap(t: f32) -> Color32 {
    const STOPS: [(f32, [f32; 3]); 7] = [
        (0.00, [6.0, 6.0, 12.0]),
        (0.15, [30.0, 12.0, 72.0]),
        (0.35, [110.0, 24.0, 122.0]),
        (0.55, [208.0, 58.0, 82.0]),
        (0.75, [250.0, 148.0, 40.0]),
        (0.90, [252.0, 228.0, 118.0]),
        (1.00, [255.0, 255.0, 232.0]),
    ];
    let t = t.clamp(0.0, 1.0);
    for w in STOPS.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let u = (t - t0) / (t1 - t0);
            let lerp = |i: usize| (c0[i] + (c1[i] - c0[i]) * u) as u8;
            return Color32::from_rgb(lerp(0), lerp(1), lerp(2));
        }
    }
    Color32::WHITE
}

/// Scrolling spectrogram rendered into a ring-buffer texture, one column per hop.
pub struct Spectrogram {
    fft: FftFrame,
    db: Vec<f32>,
    pending: f64,
    pub write_col: usize,
    pub texture: Option<TextureHandle>,
}

impl Spectrogram {
    fn new() -> Self {
        Self {
            fft: FftFrame::new(4096),
            db: Vec::new(),
            pending: 0.0,
            write_col: 0,
            texture: None,
        }
    }

    fn update(
        &mut self,
        ctx: &egui::Context,
        history: &History,
        new_frames: usize,
        s: &VizSettings,
        sample_rate: f32,
    ) {
        let texture = self.texture.get_or_insert_with(|| {
            ctx.load_texture(
                "meterbox-spectrogram",
                ColorImage::new([SPEC_COLS, SPEC_ROWS], colormap(0.0)),
                TextureOptions::LINEAR,
            )
        });

        let size = if sample_rate > 100_000.0 { 8192 } else { 4096 };
        if self.fft.size != size {
            self.fft = FftFrame::new(size);
        }

        let hop = (sample_rate / s.spectrogram_speed.max(1.0)).max(32.0) as f64;
        self.pending = (self.pending + new_frames as f64).min(hop * 8.0);
        let bin_hz = sample_rate / size as f32;
        let range = (s.spectrogram_max_db - s.spectrogram_min_db).max(1.0);
        let log_span = (FREQ_MAX / FREQ_MIN).ln();

        while self.pending >= hop {
            self.pending -= hop;
            self.fft.analyze(
                history,
                self.pending as usize,
                Signal::Mid,
                sample_rate,
                s.slope_db_per_oct,
                &mut self.db,
            );
            let pixels: Vec<Color32> = (0..SPEC_ROWS)
                .map(|row| {
                    let t = 1.0 - (row as f32 + 0.5) / SPEC_ROWS as f32;
                    let half = 0.5 / SPEC_ROWS as f32;
                    let f_lo = FREQ_MIN * ((t - half) * log_span).exp();
                    let f_hi = FREQ_MIN * ((t + half) * log_span).exp();
                    let v = sample_band(&self.db, bin_hz, f_lo, f_hi);
                    colormap((v - s.spectrogram_min_db) / range)
                })
                .collect();
            texture.set_partial(
                [self.write_col, 0],
                ColorImage {
                    size: [1, SPEC_ROWS],
                    pixels,
                },
                TextureOptions::LINEAR,
            );
            self.write_col = (self.write_col + 1) % SPEC_COLS;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    fn rbj(freq: f32, q: f32, sample_rate: f32, highpass: bool) -> Self {
        let w = 2.0 * std::f32::consts::PI * (freq / sample_rate).min(0.49);
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1) = if highpass {
            ((1.0 + cos) / 2.0, -(1.0 + cos))
        } else {
            ((1.0 - cos) / 2.0, 1.0 - cos)
        };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

#[derive(Clone, Copy, Default)]
pub struct WaveCol {
    pub min: f32,
    pub max: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

/// Scrolling min/max waveform with per-column low/mid/high band energy for coloring.
pub struct Waveform {
    pub cols: Vec<WaveCol>,
    pub write: usize,
    samples_per_col: usize,
    config: (f32, f32),
    lowpass: Biquad,
    highpass: Biquad,
    acc_min: f32,
    acc_max: f32,
    acc_bands: [f32; 3],
    acc_n: usize,
}

impl Waveform {
    fn new() -> Self {
        Self {
            cols: vec![WaveCol::default(); WAVE_COLS],
            write: 0,
            samples_per_col: 1,
            config: (0.0, 0.0),
            lowpass: Biquad::default(),
            highpass: Biquad::default(),
            acc_min: f32::MAX,
            acc_max: f32::MIN,
            acc_bands: [0.0; 3],
            acc_n: 0,
        }
    }

    fn configure(&mut self, seconds: f32, sample_rate: f32) {
        if self.config == (seconds, sample_rate) {
            return;
        }
        self.config = (seconds, sample_rate);
        self.samples_per_col = ((seconds * sample_rate) / WAVE_COLS as f32).max(1.0) as usize;
        self.lowpass = Biquad::rbj(200.0, 0.707, sample_rate, false);
        self.highpass = Biquad::rbj(2500.0, 0.707, sample_rate, true);
        self.cols.fill(WaveCol::default());
        self.acc_n = 0;
        self.acc_bands = [0.0; 3];
        self.acc_min = f32::MAX;
        self.acc_max = f32::MIN;
    }

    #[inline]
    fn push(&mut self, frame: [f32; 2]) {
        let x = Signal::Mid.sample(frame);
        let low = self.lowpass.process(x);
        let high = self.highpass.process(x);
        let mid = x - low - high;
        self.acc_min = self.acc_min.min(x);
        self.acc_max = self.acc_max.max(x);
        self.acc_bands[0] += low * low;
        self.acc_bands[1] += mid * mid;
        self.acc_bands[2] += high * high;
        self.acc_n += 1;
        if self.acc_n >= self.samples_per_col {
            let n = self.acc_n as f32;
            self.cols[self.write] = WaveCol {
                min: self.acc_min,
                max: self.acc_max,
                low: (self.acc_bands[0] / n).sqrt(),
                mid: (self.acc_bands[1] / n).sqrt(),
                high: (self.acc_bands[2] / n).sqrt(),
            };
            self.write = (self.write + 1) % WAVE_COLS;
            self.acc_n = 0;
            self.acc_bands = [0.0; 3];
            self.acc_min = f32::MAX;
            self.acc_max = f32::MIN;
        }
    }
}

pub struct Levels {
    pub peak_db: [f32; 2],
    pub hold_db: [f32; 2],
    pub rms_db: [f32; 2],
    pub clipped: [bool; 2],
    hold_time: [f32; 2],
    frame_peak: [f32; 2],
}

impl Levels {
    fn new() -> Self {
        Self {
            peak_db: [-140.0; 2],
            hold_db: [-140.0; 2],
            rms_db: [-140.0; 2],
            clipped: [false; 2],
            hold_time: [0.0; 2],
            frame_peak: [0.0; 2],
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[inline]
    fn push(&mut self, frame: [f32; 2]) {
        self.frame_peak[0] = self.frame_peak[0].max(frame[0].abs());
        self.frame_peak[1] = self.frame_peak[1].max(frame[1].abs());
    }

    fn update(&mut self, history: &History, s: &VizSettings, sample_rate: f32, dt: f32) {
        let n = ((s.rms_window_ms / 1000.0 * sample_rate) as usize).clamp(1, HISTORY_LEN);
        let mut sums = [0.0f64; 2];
        for f in history.iter_range(n, 0) {
            sums[0] += (f[0] * f[0]) as f64;
            sums[1] += (f[1] * f[1]) as f64;
        }
        for ch in 0..2 {
            let p = gain_to_db(self.frame_peak[ch]);
            if self.frame_peak[ch] >= 1.0 {
                self.clipped[ch] = true;
            }
            self.frame_peak[ch] = 0.0;

            self.peak_db[ch] = if p > self.peak_db[ch] {
                p
            } else {
                (self.peak_db[ch] - 24.0 * dt).max(p)
            };
            if p >= self.hold_db[ch] {
                self.hold_db[ch] = p;
                self.hold_time[ch] = 0.0;
            } else {
                self.hold_time[ch] += dt;
                if self.hold_time[ch] > s.peak_hold_s {
                    self.hold_db[ch] = (self.hold_db[ch] - 30.0 * dt).max(self.peak_db[ch]);
                }
            }
            self.rms_db[ch] = gain_to_db(((sums[ch] / n as f64).sqrt()) as f32);
        }
    }
}

pub struct Stereo {
    pub correlation: f32,
    pub balance: f32,
    pub gonio_gain: f32,
}

impl Stereo {
    fn update(&mut self, history: &History, s: &VizSettings, sample_rate: f32, dt: f32) {
        let n = ((0.1 * sample_rate) as usize).max(1);
        let (mut lr, mut ll, mut rr) = (0.0f64, 0.0f64, 0.0f64);
        for f in history.iter_range(n, 0) {
            lr += (f[0] * f[1]) as f64;
            ll += (f[0] * f[0]) as f64;
            rr += (f[1] * f[1]) as f64;
        }
        let corr = if ll * rr > 1e-18 {
            (lr / (ll * rr).sqrt()) as f32
        } else {
            0.0
        };
        let (al, ar) = (ll.sqrt(), rr.sqrt());
        let balance = if al + ar > 1e-9 {
            ((ar - al) / (ar + al)) as f32
        } else {
            0.0
        };
        let a = 1.0 - (-dt / 0.15).exp();
        self.correlation += (corr - self.correlation) * a;
        self.balance += (balance - self.balance) * a;

        let target = if s.gonio_auto_gain {
            // Plotted coordinates are M/S, which can reach sqrt(2) times the L/R peak. A longer
            // window than the plotted one keeps transients from pumping the scale.
            let peak = history
                .iter_range((0.5 * sample_rate) as usize, 0)
                .fold(0.0f32, |m, f| {
                    let mid = (f[0] + f[1]).abs();
                    let side = (f[0] - f[1]).abs();
                    m.max(mid.max(side) * std::f32::consts::FRAC_1_SQRT_2)
                });
            (0.9 / peak.max(1e-4)).clamp(1.0, 16.0)
        } else {
            1.0
        };
        // Shrink quickly when the signal gets louder, grow slowly when it gets quieter.
        let tau = if target < self.gonio_gain { 0.05 } else { 0.8 };
        self.gonio_gain += (target - self.gonio_gain) * (1.0 - (-dt / tau).exp());
    }
}

pub fn gonio_points(sample_rate: f32) -> usize {
    ((0.04 * sample_rate) as usize).clamp(256, 16384)
}

pub struct LoudnessHistory {
    pub momentary: VecDeque<f32>,
    pub short_term: VecDeque<f32>,
    acc: f32,
}

impl LoudnessHistory {
    pub fn clear(&mut self) {
        self.momentary.clear();
        self.short_term.clear();
    }

    fn update(&mut self, shared: &SharedState, dt: f32) {
        let period = 1.0 / LOUDNESS_HISTORY_RATE;
        self.acc = (self.acc + dt).min(period * 4.0);
        while self.acc >= period {
            self.acc -= period;
            self.momentary
                .push_back(shared.loudness.momentary.load(Ordering::Relaxed));
            self.short_term
                .push_back(shared.loudness.short_term.load(Ordering::Relaxed));
            while self.momentary.len() > LOUDNESS_HISTORY_MAX {
                self.momentary.pop_front();
                self.short_term.pop_front();
            }
        }
    }
}

pub struct Analyzer {
    pub history: History,
    pub spectrum: Spectrum,
    pub spectrogram: Spectrogram,
    pub waveform: Waveform,
    pub levels: Levels,
    pub stereo: Stereo,
    pub loudness_history: LoudnessHistory,
    pub sample_rate: f32,
    idle_time: f32,
}

impl Analyzer {
    pub fn new() -> Self {
        Self {
            history: History::new(),
            spectrum: Spectrum::new(),
            spectrogram: Spectrogram::new(),
            waveform: Waveform::new(),
            levels: Levels::new(),
            stereo: Stereo {
                correlation: 0.0,
                balance: 0.0,
                gonio_gain: 1.0,
            },
            loudness_history: LoudnessHistory {
                momentary: VecDeque::new(),
                short_term: VecDeque::new(),
                acc: 0.0,
            },
            sample_rate: 48_000.0,
            idle_time: 0.0,
        }
    }

    #[inline]
    fn push_frame(&mut self, frame: [f32; 2]) {
        self.history.push(frame);
        self.waveform.push(frame);
        self.levels.push(frame);
    }

    pub fn update(
        &mut self,
        ctx: &egui::Context,
        shared: &SharedState,
        s: &VizSettings,
        dt: f32,
    ) {
        self.sample_rate = shared.sample_rate.load(Ordering::Relaxed).max(1.0);
        let sr = self.sample_rate;
        self.waveform.configure(s.waveform_seconds, sr);

        let mut new_frames = 0;
        if let Ok(mut consumer) = shared.consumer.lock() {
            let available = consumer.slots();
            if let Ok(chunk) = consumer.read_chunk(available) {
                let (a, b) = chunk.as_slices();
                for &frame in a.iter().chain(b.iter()) {
                    self.push_frame(frame);
                }
                new_frames = available;
                chunk.commit_all();
            }
        }

        // When the host stops calling `process()` (bypass, stopped transport in some hosts),
        // feed silence so the displays decay instead of freezing on the last block.
        if new_frames == 0 {
            self.idle_time += dt;
            if self.idle_time > 0.25 {
                let n = (sr * dt) as usize;
                for _ in 0..n {
                    self.push_frame([0.0; 2]);
                }
                new_frames = n;
            }
        } else {
            self.idle_time = 0.0;
        }

        self.levels.update(&self.history, s, sr, dt);
        self.stereo.update(&self.history, s, sr, dt);
        self.loudness_history.update(shared, dt);
        match s.main_view {
            MainView::Spectrum => self.spectrum.update(&self.history, s, sr, dt),
            MainView::Spectrogram => {
                self.spectrogram
                    .update(ctx, &self.history, new_frames, s, sr)
            }
        }
    }
}
