use super::History;
use crate::dsp::BandSplit;
use crate::settings::{StereoColor, StereoMode, StereoSettings};
use crate::util::{gain_to_db, smooth_coeff};
use std::collections::VecDeque;

pub const POLAR_BINS: usize = 121;
const MAX_POINTS: usize = 8192;
const CORR_HISTORY: usize = 900;

pub struct StereoAnalyzer {
    /// (left, right) per point.
    pub points: Vec<[f32; 2]>,
    /// Per-point band magnitudes (RGB coloring) or per-band point sets (multi-band).
    pub point_bands: Vec<[f32; 3]>,
    pub band_points: [Vec<[f32; 2]>; 3],
    pub correlation: f32,
    pub balance: f32,
    pub width: f32,
    pub band_correlation: [f32; 3],
    pub correlation_history: VecDeque<f32>,
    pub gain: f32,
    /// Level (dB) per angle bin, -90 (left) .. +90 (right) degrees.
    pub polar: [f32; POLAR_BINS],
    pub polar_peak: [f32; POLAR_BINS],
    hist_acc: f32,
    split: [BandSplit; 2],
    sr: f32,
}

fn corr(l: &[f32], r: &[f32]) -> f32 {
    let (mut lr, mut ll, mut rr) = (0.0f64, 0.0f64, 0.0f64);
    for (&a, &b) in l.iter().zip(r) {
        lr += (a * b) as f64;
        ll += (a * a) as f64;
        rr += (b * b) as f64;
    }
    if ll * rr > 1e-18 {
        (lr / (ll * rr).sqrt()) as f32
    } else {
        0.0
    }
}

impl StereoAnalyzer {
    pub fn new() -> Self {
        Self {
            points: Vec::new(),
            point_bands: Vec::new(),
            band_points: [Vec::new(), Vec::new(), Vec::new()],
            correlation: 0.0,
            balance: 0.0,
            width: 0.0,
            band_correlation: [0.0; 3],
            correlation_history: VecDeque::new(),
            gain: 1.0,
            polar: [-120.0; POLAR_BINS],
            polar_peak: [-120.0; POLAR_BINS],
            hist_acc: 0.0,
            split: [BandSplit::default(); 2],
            sr: 0.0,
        }
    }

    pub fn update(&mut self, h: &History, s: &StereoSettings, sr: f32, dt: f32) {
        if self.sr != sr {
            self.sr = sr;
            self.split = [BandSplit::new(sr), BandSplit::new(sr)];
        }
        let n = ((s.window_ms / 1000.0 * sr) as usize).clamp(64, 1 << 16);
        let stride = n.div_ceil(MAX_POINTS);
        self.points.clear();
        self.points.extend(h.frames(n, 0).step_by(stride));

        // Band-split over the display window plus a warm-up so the filters settle.
        let need_bands = s.color != StereoColor::Solid || s.band_correlation;
        let corr_n = ((0.1 * sr) as usize).max(n);
        let mut band_l: [Vec<f32>; 3] = Default::default();
        let mut band_r: [Vec<f32>; 3] = Default::default();
        if need_bands {
            let warm = 2048;
            self.split = [BandSplit::new(sr), BandSplit::new(sr)];
            let total = corr_n + warm;
            for (i, f) in h.frames(total, 0).enumerate() {
                let bl = self.split[0].process(f[0]);
                let br = self.split[1].process(f[1]);
                if i >= warm {
                    for b in 0..3 {
                        band_l[b].push(bl[b]);
                        band_r[b].push(br[b]);
                    }
                }
            }
        }
        self.point_bands.clear();
        for b in self.band_points.iter_mut() {
            b.clear();
        }
        if need_bands && !band_l[0].is_empty() {
            let skip = corr_n - n;
            match s.color {
                StereoColor::Rgb => {
                    for i in (skip..corr_n).step_by(stride) {
                        let m = |b: usize| (band_l[b][i].abs() + band_r[b][i].abs()) * 0.5;
                        self.point_bands.push([m(0), m(1), m(2)]);
                    }
                }
                StereoColor::MultiBand => {
                    for b in 0..3 {
                        for i in (skip..corr_n).step_by(stride) {
                            self.band_points[b].push([band_l[b][i], band_r[b][i]]);
                        }
                    }
                }
                StereoColor::Solid => {}
            }
        }

        // Correlation and balance over 100 ms.
        let cn = (0.1 * sr) as usize;
        let (mut lr, mut ll, mut rr, mut mm, mut ss) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for f in h.frames(cn, 0) {
            let (l, r) = (f[0] as f64, f[1] as f64);
            lr += l * r;
            ll += l * l;
            rr += r * r;
            mm += (l + r) * (l + r) * 0.25;
            ss += (l - r) * (l - r) * 0.25;
        }
        let c = if ll * rr > 1e-18 { (lr / (ll * rr).sqrt()) as f32 } else { 0.0 };
        let (al, ar) = (ll.sqrt(), rr.sqrt());
        let bal = if al + ar > 1e-9 { ((ar - al) / (ar + al)) as f32 } else { 0.0 };
        let width = if mm + ss > 1e-18 { (ss / (mm + ss)) as f32 } else { 0.0 };
        let a = smooth_coeff(dt, 0.15);
        self.correlation += (c - self.correlation) * a;
        self.balance += (bal - self.balance) * a;
        self.width += (width - self.width) * a;
        if s.band_correlation && !band_l[0].is_empty() {
            let len = band_l[0].len();
            let start = len.saturating_sub(cn);
            for b in 0..3 {
                let v = corr(&band_l[b][start..], &band_r[b][start..]);
                self.band_correlation[b] += (v - self.band_correlation[b]) * a;
            }
        }

        self.hist_acc += dt;
        while self.hist_acc >= 1.0 / 30.0 {
            self.hist_acc -= 1.0 / 30.0;
            self.correlation_history.push_back(self.correlation);
            while self.correlation_history.len() > CORR_HISTORY {
                self.correlation_history.pop_front();
            }
        }

        if s.mode == StereoMode::PolarLevel {
            let mut acc = [0.0f32; POLAR_BINS];
            for f in h.frames(n, 0) {
                let m = (f[0] + f[1]) * std::f32::consts::FRAC_1_SQRT_2;
                let sd = (f[0] - f[1]) * std::f32::consts::FRAC_1_SQRT_2;
                let amp = (m * m + sd * sd).sqrt();
                if amp < 1e-6 {
                    continue;
                }
                // Angle from the mid axis; fold the back half onto the front (phase-inverted).
                let mut ang = sd.atan2(m.abs()); // -pi/2..pi/2, positive = left
                ang = -ang;
                let bin = (((ang / std::f32::consts::PI) + 0.5) * (POLAR_BINS - 1) as f32)
                    .round()
                    .clamp(0.0, (POLAR_BINS - 1) as f32) as usize;
                acc[bin] = acc[bin].max(amp);
            }
            let fall = 20.0 * dt;
            for i in 0..POLAR_BINS {
                let v = gain_to_db(acc[i]).max(-120.0);
                self.polar[i] = if v > self.polar[i] { v } else { (self.polar[i] - fall * 2.0).max(v) };
                self.polar_peak[i] = if v > self.polar_peak[i] { v } else { (self.polar_peak[i] - fall * 0.25).max(v) };
            }
        }

        let target = if s.auto_gain {
            // Plotted coordinates are M/S, which can reach sqrt(2) times the L/R peak. A longer
            // window than the plotted one keeps transients from pumping the scale.
            let peak = h.frames((0.5 * sr) as usize, 0).fold(0.0f32, |m, f| {
                let mid = (f[0] + f[1]).abs();
                let side = (f[0] - f[1]).abs();
                m.max(mid.max(side) * std::f32::consts::FRAC_1_SQRT_2)
            });
            (0.9 / peak.max(1e-4)).clamp(1.0, 16.0)
        } else {
            1.0
        };
        // Shrink quickly when the signal gets louder, grow slowly when it gets quieter.
        let tau = if target < self.gain { 0.05 } else { 0.8 };
        self.gain += (target - self.gain) * smooth_coeff(dt, tau);
    }
}

impl Default for StereoAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}
