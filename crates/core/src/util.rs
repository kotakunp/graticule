//! Small helpers shared by analysis and drawing code.

use crate::settings::FreqScale;

pub const SILENCE_DB: f32 = -200.0;

#[inline]
pub fn gain_to_db(gain: f32) -> f32 {
    if gain <= 1e-10 {
        SILENCE_DB
    } else {
        20.0 * gain.log10()
    }
}

#[inline]
pub fn power_to_db(power: f32) -> f32 {
    if power <= 1e-20 {
        SILENCE_DB
    } else {
        10.0 * power.log10()
    }
}

#[inline]
pub fn db_to_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[inline]
pub fn db_to_power(db: f32) -> f32 {
    10f32.powf(db / 10.0)
}

/// One-pole smoothing coefficient for a time constant.
#[inline]
pub fn smooth_coeff(dt: f32, tau: f32) -> f32 {
    if tau <= 0.0 {
        1.0
    } else {
        1.0 - (-dt / tau).exp()
    }
}

pub fn fmt_db(v: f32) -> String {
    if v.is_finite() && v > -150.0 {
        format!("{v:.1}")
    } else {
        "-inf".to_owned()
    }
}

pub fn fmt_db_signed(v: f32) -> String {
    if v.is_finite() && v > -150.0 {
        format!("{v:+.1}")
    } else {
        "-inf".to_owned()
    }
}

pub fn fmt_freq(f: f32) -> String {
    if f >= 1000.0 {
        let k = f / 1000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{}k", k.round())
        } else {
            format!("{k:.1}k")
        }
    } else {
        format!("{}", f.round())
    }
}

pub fn fmt_freq_precise(f: f32) -> String {
    if f >= 1000.0 {
        format!("{:.2} kHz", f / 1000.0)
    } else {
        format!("{f:.1} Hz")
    }
}

pub fn fmt_duration(seconds: f64) -> String {
    let s = seconds.max(0.0);
    let h = (s / 3600.0).floor();
    let m = ((s - h * 3600.0) / 60.0).floor();
    let sec = s - h * 3600.0 - m * 60.0;
    if h > 0.0 {
        format!("{}:{:02}:{:04.1}", h as u32, m as u32, sec)
    } else {
        format!("{}:{:04.1}", m as u32, sec)
    }
}

pub const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

/// Fractional MIDI note number for a frequency.
#[inline]
pub fn freq_to_midi(f: f32, a4: f32) -> f32 {
    69.0 + 12.0 * (f / a4).log2()
}

#[inline]
pub fn midi_to_freq(m: f32, a4: f32) -> f32 {
    a4 * 2f32.powf((m - 69.0) / 12.0)
}

/// Note name, octave and cents offset.
pub fn note_parts(f: f32, a4: f32) -> Option<(&'static str, i32, f32)> {
    if !(f.is_finite() && f > 0.0) {
        return None;
    }
    let midi = freq_to_midi(f, a4);
    let n = midi.round() as i32;
    Some((NOTE_NAMES[n.rem_euclid(12) as usize], n.div_euclid(12) - 1, (midi - n as f32) * 100.0))
}

pub fn note_name(f: f32, a4: f32) -> String {
    match note_parts(f, a4) {
        Some((n, o, c)) => format!("{n}{o} {:+}c", c.round() as i32),
        None => String::new(),
    }
}

#[inline]
fn mel(f: f32) -> f32 {
    2595.0 * (1.0 + f / 700.0).log10()
}

#[inline]
fn mel_inv(m: f32) -> f32 {
    700.0 * (10f32.powf(m / 2595.0) - 1.0)
}

/// Maps frequencies to a 0..1 axis position.
#[derive(Clone, Copy, Debug)]
pub struct FreqAxis {
    pub scale: FreqScale,
    pub min: f32,
    pub max: f32,
}

impl FreqAxis {
    pub fn new(scale: FreqScale, min: f32, max: f32) -> Self {
        let min = min.max(1.0);
        Self {
            scale,
            min,
            max: max.max(min * 1.01),
        }
    }

    #[inline]
    pub fn to_t(&self, f: f32) -> f32 {
        match self.scale {
            FreqScale::Log => (f.max(1e-3) / self.min).ln() / (self.max / self.min).ln(),
            FreqScale::Linear => (f - self.min) / (self.max - self.min),
            FreqScale::Mel => (mel(f) - mel(self.min)) / (mel(self.max) - mel(self.min)),
        }
    }

    #[inline]
    pub fn from_t(&self, t: f32) -> f32 {
        match self.scale {
            FreqScale::Log => self.min * (self.max / self.min).powf(t),
            FreqScale::Linear => self.min + (self.max - self.min) * t,
            FreqScale::Mel => mel_inv(mel(self.min) + (mel(self.max) - mel(self.min)) * t),
        }
    }

    /// Grid lines: (frequency, is_major).
    pub fn ticks(&self) -> Vec<(f32, bool)> {
        let mut v = Vec::new();
        match self.scale {
            FreqScale::Linear => {
                let span = self.max - self.min;
                let step = nice_step(span / 8.0);
                let mut f = (self.min / step).ceil() * step;
                while f <= self.max {
                    v.push((f, true));
                    f += step;
                }
            }
            _ => {
                for decade in [1.0f32, 10.0, 100.0, 1000.0, 10000.0] {
                    for m in 1..10 {
                        let f = decade * m as f32;
                        if f >= self.min && f <= self.max {
                            v.push((f, matches!(m, 1 | 2 | 5)));
                        }
                    }
                }
            }
        }
        v
    }
}

/// Rounds a step up to 1, 2 or 5 times a power of ten.
pub fn nice_step(raw: f32) -> f32 {
    let raw = raw.max(1e-9);
    let p = 10f32.powf(raw.log10().floor());
    let m = raw / p;
    let n = if m <= 1.0 {
        1.0
    } else if m <= 2.0 {
        2.0
    } else if m <= 5.0 {
        5.0
    } else {
        10.0
    };
    n * p
}

/// xorshift noise used by test signals.
#[derive(Clone, Copy)]
pub struct Noise(pub u32);

impl Noise {
    #[inline]
    pub fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}
