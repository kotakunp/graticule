use super::{History, Pitch};
use crate::dsp::loudness::{channel_names, LoudnessSnapshot};
use crate::settings::{LoudnessSettings, RmsMode, TunerSettings, VuKind, VuSettings};
use crate::tap::SourceShared;
use crate::util::{db_to_gain, freq_to_midi, gain_to_db, smooth_coeff};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;

#[derive(Clone, Debug)]
pub struct ChannelLevel {
    pub name: &'static str,
    pub peak: f32,
    pub rms: f32,
    pub clipped: bool,
}

pub struct Levels {
    pub peak_db: [f32; 2],
    pub hold_db: [f32; 2],
    pub rms_db: [f32; 2],
    pub clipped: [bool; 2],
    pub crest_db: f32,
    pub peak_max_db: f32,
    pub rms_max_db: f32,
    /// Peak to short-term loudness ratio (3 s peak minus short-term LUFS).
    pub psr: f32,
    pub loudness: LoudnessSnapshot,
    pub surround: Vec<ChannelLevel>,
    pub rms_window_s: f32,
    hold_time: [f32; 2],
    frame_peak: [f32; 2],
    recent_peaks: VecDeque<(f32, f32)>,
    clock: f32,
}

impl Levels {
    pub fn new() -> Self {
        Self {
            peak_db: [-200.0; 2],
            hold_db: [-200.0; 2],
            rms_db: [-200.0; 2],
            clipped: [false; 2],
            crest_db: 0.0,
            peak_max_db: -200.0,
            rms_max_db: -200.0,
            psr: f32::NAN,
            loudness: LoudnessSnapshot::default(),
            surround: Vec::new(),
            rms_window_s: 0.3,
            hold_time: [0.0; 2],
            frame_peak: [0.0; 2],
            recent_peaks: VecDeque::new(),
            clock: 0.0,
        }
    }

    pub fn reset(&mut self) {
        let surround = std::mem::take(&mut self.surround);
        *self = Self::new();
        self.surround = surround;
    }

    #[inline]
    pub fn push(&mut self, f: [f32; 2]) {
        self.frame_peak[0] = self.frame_peak[0].max(f[0].abs());
        self.frame_peak[1] = self.frame_peak[1].max(f[1].abs());
    }

    pub fn update(&mut self, h: &History, src: &SourceShared, s: &LoudnessSettings, sr: f32, dt: f32) {
        self.clock += dt;
        let window = match s.rms_mode {
            RmsMode::Fast => 0.3,
            RmsMode::Slow => 1.0,
            RmsMode::Custom => (s.rms_custom_ms / 1000.0).clamp(0.01, 5.0),
        };
        self.rms_window_s = window;
        let n = ((window * sr) as usize).clamp(1, super::HISTORY_LEN);
        let mut sums = [0.0f64; 2];
        let mut win_peak = 0.0f32;
        for f in h.frames(n, 0) {
            sums[0] += (f[0] * f[0]) as f64;
            sums[1] += (f[1] * f[1]) as f64;
            win_peak = win_peak.max(f[0].abs()).max(f[1].abs());
        }
        let plus3 = if s.rms_plus3 { 3.0103 } else { 0.0 };
        for ch in 0..2 {
            let p = gain_to_db(self.frame_peak[ch]);
            if self.frame_peak[ch] >= 1.0 {
                self.clipped[ch] = true;
            }
            self.frame_peak[ch] = 0.0;
            self.peak_db[ch] = if p > self.peak_db[ch] { p } else { (self.peak_db[ch] - 26.0 * dt).max(p) };
            if p >= self.hold_db[ch] {
                self.hold_db[ch] = p;
                self.hold_time[ch] = 0.0;
            } else {
                self.hold_time[ch] += dt;
                if self.hold_time[ch] > s.peak_hold_s {
                    self.hold_db[ch] = (self.hold_db[ch] - 30.0 * dt).max(self.peak_db[ch]);
                }
            }
            self.rms_db[ch] = gain_to_db(((sums[ch] / n as f64).sqrt()) as f32) + plus3;
            self.peak_max_db = self.peak_max_db.max(p);
            self.rms_max_db = self.rms_max_db.max(self.rms_db[ch]);
        }
        let rms = self.rms_db[0].max(self.rms_db[1]);
        self.crest_db = if rms > -150.0 { gain_to_db(win_peak) - rms } else { 0.0 };

        let frame_max = self.peak_db[0].max(self.peak_db[1]);
        self.recent_peaks.push_back((self.clock, frame_max));
        while self.recent_peaks.front().map(|p| self.clock - p.0 > 3.0).unwrap_or(false) {
            self.recent_peaks.pop_front();
        }
        let peak3 = self.recent_peaks.iter().fold(-200.0f32, |m, p| m.max(p.1));

        let channels = src.channels();
        self.loudness = src.loudness.snapshot(channels);
        self.psr = peak3 - self.loudness.short_term;
        self.surround.clear();
        if channels > 2 {
            let names = channel_names(channels);
            for (ch, name) in names.iter().enumerate().take(channels) {
                self.surround.push(ChannelLevel {
                    name,
                    peak: src.meters.peak[ch].load(Ordering::Relaxed),
                    rms: src.meters.rms[ch].load(Ordering::Relaxed) + plus3,
                    clipped: src.meters.clipped[ch].load(Ordering::Relaxed),
                });
            }
        }
    }
}

impl Default for Levels {
    fn default() -> Self {
        Self::new()
    }
}

/// Analog meter ballistics, simulated per sample.
#[derive(Clone, Copy, Default)]
struct Needle {
    x: f32,
    v: f32,
}

pub struct VuMeters {
    kind: VuKind,
    sr: f32,
    /// L, R, M, S
    needles: [Needle; 4],
    wn: f32,
    zeta: f32,
    attack: f32,
    release: f32,
    peak: [f32; 4],
    /// Displayed reading in dBFS (sine-peak calibrated) for L, R, M, S.
    pub reading_db: [f32; 4],
    /// Peak LED time remaining per meter.
    pub led: [f32; 4],
    pub clip: [f32; 4],
}

impl VuMeters {
    pub fn new(sr: f32) -> Self {
        let mut v = Self {
            kind: VuKind::Vu,
            sr,
            needles: [Needle::default(); 4],
            wn: 0.0,
            zeta: 0.0,
            attack: 0.0,
            release: 0.0,
            peak: [0.0; 4],
            reading_db: [-200.0; 4],
            led: [0.0; 4],
            clip: [0.0; 4],
        };
        v.set_kind(VuKind::Vu);
        v
    }

    fn set_kind(&mut self, kind: VuKind) {
        self.kind = kind;
        self.needles = [Needle::default(); 4];
        // VU: 99% of a step in 300 ms with about 1.5% overshoot (IEC 60268-17).
        self.zeta = 0.81;
        self.wn = 16.0;
        // Quasi-peak attack time constants chosen to match the standard tone-burst responses;
        // release given as dB per second.
        let (tau, fall_db_s) = match kind {
            VuKind::Vu => (0.0, 0.0),
            // 10 ms burst reads -2 dB.
            VuKind::PpmBbc => (0.00254, 24.0 / 2.8),
            VuKind::PpmEbu => (0.00254, 24.0 / 2.8),
            // 10 ms burst reads -1 dB.
            VuKind::PpmDin => (0.00147, 20.0 / 1.5),
            // 5 ms burst reads -1 dB.
            VuKind::PpmNordic => (0.000745, 20.0 / 1.7),
        };
        self.attack = if tau > 0.0 { 1.0 - (-1.0 / (tau * self.sr)).exp() } else { 1.0 };
        self.release = db_to_gain(-fall_db_s / self.sr);
    }

    #[inline]
    pub fn push(&mut self, f: [f32; 2]) {
        let m = 0.5 * (f[0] + f[1]);
        let s = 0.5 * (f[0] - f[1]);
        let xs = [f[0], f[1], m, s];
        let dt = 1.0 / self.sr;
        for i in 0..4 {
            let a = xs[i].abs();
            self.peak[i] = self.peak[i].max(a);
            let n = &mut self.needles[i];
            if self.kind == VuKind::Vu {
                // Mean of a full-wave rectified sine is 2/pi of its peak.
                let u = a * std::f32::consts::FRAC_PI_2;
                let acc = self.wn * self.wn * (u - n.x) - 2.0 * self.zeta * self.wn * n.v;
                n.v += acc * dt;
                n.x += n.v * dt;
            } else if a > n.x {
                n.x += (a - n.x) * self.attack;
            } else {
                n.x *= self.release;
            }
        }
    }

    pub fn update(&mut self, s: &VuSettings, dt: f32) {
        if s.kind != self.kind {
            self.set_kind(s.kind);
        }
        let led = db_to_gain(s.peak_dbfs);
        let clip = db_to_gain(s.clip_dbfs);
        for i in 0..4 {
            self.reading_db[i] = gain_to_db(self.needles[i].x.max(0.0));
            self.led[i] = (self.led[i] - dt).max(0.0);
            self.clip[i] = (self.clip[i] - dt).max(0.0);
            if self.peak[i] >= led {
                self.led[i] = 0.4;
            }
            if self.peak[i] >= clip {
                self.clip[i] = 1.5;
            }
            self.peak[i] = 0.0;
        }
    }

    pub fn kind(&self) -> VuKind {
        self.kind
    }
}

pub struct Tuner {
    pub freq: Option<f32>,
    pub midi: Option<f32>,
    pub cents_smoothed: f32,
    pub confidence: f32,
    /// Fractional MIDI note per tick (30 Hz), None when no pitch.
    pub history: VecDeque<Option<f32>>,
    acc: f32,
    hold: f32,
}

impl Tuner {
    pub fn new() -> Self {
        Self {
            freq: None,
            midi: None,
            cents_smoothed: 0.0,
            confidence: 0.0,
            history: VecDeque::new(),
            acc: 0.0,
            hold: 0.0,
        }
    }

    pub fn update(&mut self, p: &Pitch, s: &TunerSettings, dt: f32) {
        match p.freq {
            Some(f) => {
                let midi = freq_to_midi(f, s.a4_hz);
                let cents = (midi - midi.round()) * 100.0;
                let jump = self.midi.map(|m| (m.round() - midi.round()).abs() > 0.5).unwrap_or(true);
                if jump {
                    self.cents_smoothed = cents;
                } else {
                    self.cents_smoothed += (cents - self.cents_smoothed) * smooth_coeff(dt, 0.08);
                }
                self.freq = Some(f);
                self.midi = Some(midi);
                self.confidence = p.estimate.map(|e| e.confidence).unwrap_or(0.0);
                self.hold = 0.0;
            }
            None => {
                // Hold the last note briefly so short gaps don't blank the display.
                self.hold += dt;
                if self.hold > 0.6 {
                    self.freq = None;
                    self.midi = None;
                    self.confidence = 0.0;
                }
            }
        }
        self.acc += dt;
        while self.acc >= 1.0 / 30.0 {
            self.acc -= 1.0 / 30.0;
            self.history.push_back(p.freq.map(|f| freq_to_midi(f, s.a4_hz)));
            while self.history.len() > 300 {
                self.history.pop_front();
            }
        }
    }
}

impl Default for Tuner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vu_ballistics_match_standard() {
        let sr = 48_000.0;
        let mut vu = VuMeters::new(sr);
        let mut t99 = None;
        let mut max = 0.0f32;
        for i in 0..(sr as usize) {
            let x = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / sr).sin();
            vu.push([x, x]);
            let v = vu.needles[0].x;
            max = max.max(v);
            if t99.is_none() && v >= 0.99 {
                t99 = Some(i as f32 / sr);
            }
        }
        let t = t99.expect("reaches 99%");
        assert!((0.25..0.35).contains(&t), "99% at {t}s");
        assert!(max > 1.0 && max < 1.03, "overshoot {max}");
        assert!((vu.needles[0].x - 1.0).abs() < 0.01);
    }

    #[test]
    fn ppm_reads_tone_bursts() {
        let sr = 48_000.0;
        let mut vu = VuMeters::new(sr);
        vu.update(&VuSettings { kind: VuKind::PpmEbu, ..Default::default() }, 0.0);
        let burst = (0.01 * sr) as usize;
        let mut max = 0.0f32;
        for i in 0..burst {
            let x = (2.0 * std::f32::consts::PI * 5000.0 * i as f32 / sr).sin();
            vu.push([x, x]);
            max = max.max(vu.needles[0].x);
        }
        let db = gain_to_db(max);
        assert!((db + 2.0).abs() < 0.3, "10 ms burst reads {db} dB");
    }
}
