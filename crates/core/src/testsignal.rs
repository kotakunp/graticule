//! Built-in test signals for the standalone app (and for checking meter calibration).

use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestSignal {
    #[default]
    Music,
    Sine1k,
    Sweep,
    PinkNoise,
    WhiteNoise,
    OutOfPhase,
    LeftOnly,
    Silence,
}

impl TestSignal {
    pub const ALL: &'static [TestSignal] = &[
        TestSignal::Music,
        TestSignal::Sine1k,
        TestSignal::Sweep,
        TestSignal::PinkNoise,
        TestSignal::WhiteNoise,
        TestSignal::OutOfPhase,
        TestSignal::LeftOnly,
        TestSignal::Silence,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TestSignal::Music => "Demo music",
            TestSignal::Sine1k => "1 kHz sine, -18 dBFS",
            TestSignal::Sweep => "Log sweep 20 Hz - 20 kHz",
            TestSignal::PinkNoise => "Pink noise, -20 dBFS RMS",
            TestSignal::WhiteNoise => "White noise",
            TestSignal::OutOfPhase => "440 Hz, right inverted",
            TestSignal::LeftOnly => "440 Hz, left only",
            TestSignal::Silence => "Silence",
        }
    }
}

pub struct SignalGen {
    pub kind: TestSignal,
    sample_rate: f64,
    t: f64,
    phase: f64,
    kick_phase: f64,
    seed: u32,
    pink: [[f64; 7]; 2],
}

impl SignalGen {
    pub fn new(kind: TestSignal, sample_rate: f32) -> Self {
        Self {
            kind,
            sample_rate: sample_rate.max(1.0) as f64,
            t: 0.0,
            phase: 0.0,
            kick_phase: 0.0,
            seed: 0x1234_5678,
            pink: [[0.0; 7]; 2],
        }
    }

    fn noise(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f64 / u32::MAX as f64 * 2.0 - 1.0
    }

    /// Paul Kellet's refined pink noise filter.
    fn pink(&mut self, ch: usize) -> f64 {
        let w = self.noise();
        let b = &mut self.pink[ch];
        b[0] = 0.99886 * b[0] + w * 0.0555179;
        b[1] = 0.99332 * b[1] + w * 0.0750759;
        b[2] = 0.96900 * b[2] + w * 0.1538520;
        b[3] = 0.86650 * b[3] + w * 0.3104856;
        b[4] = 0.55000 * b[4] + w * 0.5329522;
        b[5] = -0.7616 * b[5] - w * 0.0168980;
        let out = b.iter().sum::<f64>() + w * 0.5362;
        b[6] = w * 0.115926;
        out * 0.059
    }

    fn music(&mut self) -> [f64; 2] {
        let t = self.t;
        let dt = 1.0 / self.sample_rate;
        let beat = (t * 2.0).fract();
        let kick_env = (-beat * 7.0).exp();
        self.kick_phase += TAU * (45.0 + 110.0 * (-beat * 35.0).exp()) * dt;
        let kick = self.kick_phase.sin() * kick_env * 0.55;
        let hat_env = (-(t * 8.0 + 0.5).fract() * 45.0).exp();
        let hat_l = self.noise() * hat_env * 0.12;
        let hat_r = self.noise() * hat_env * 0.12;
        let lfo = (TAU * 0.2 * t).sin();
        let bar = (t / 2.0).floor() as i64 % 4;
        let root = [220.0, 174.61, 261.63, 196.0][bar as usize];
        let notes = [root, root * 1.25, root * 1.5, root * 2.0];
        let chord: f64 = notes.iter().map(|f| (TAU * f * t).sin()).sum::<f64>() * 0.05;
        let chord_r: f64 = notes.iter().map(|f| (TAU * f * t + 0.6).sin()).sum::<f64>() * 0.05;
        let lead = (TAU * root * 4.0 * t + 3.0 * (TAU * 5.0 * t).sin()).sin() * 0.04;
        [
            kick + chord * (1.0 + 0.4 * lfo) + hat_l + lead * 0.6,
            kick + chord_r * (1.0 - 0.4 * lfo) + hat_r + lead,
        ]
    }

    pub fn next(&mut self) -> [f32; 2] {
        let dt = 1.0 / self.sample_rate;
        let out = match self.kind {
            TestSignal::Music => self.music(),
            TestSignal::Sine1k => {
                self.phase = (self.phase + 1000.0 * dt).fract();
                let x = (TAU * self.phase).sin() * 0.125_892_5;
                [x, x]
            }
            TestSignal::Sweep => {
                let period = 10.0;
                let k = (20_000.0f64 / 20.0).ln();
                let pos = (self.t % period) / period;
                let f = 20.0 * (k * pos).exp();
                self.phase = (self.phase + f * dt).fract();
                let x = (TAU * self.phase).sin() * 0.25;
                [x, x]
            }
            TestSignal::PinkNoise => [self.pink(0), self.pink(1)],
            TestSignal::WhiteNoise => {
                let l = self.noise() * 0.25;
                let r = self.noise() * 0.25;
                [l, r]
            }
            TestSignal::OutOfPhase => {
                self.phase = (self.phase + 440.0 * dt).fract();
                let x = (TAU * self.phase).sin() * 0.25;
                [x, -x]
            }
            TestSignal::LeftOnly => {
                self.phase = (self.phase + 440.0 * dt).fract();
                [(TAU * self.phase).sin() * 0.25, 0.0]
            }
            TestSignal::Silence => [0.0, 0.0],
        };
        self.t += dt;
        [out[0] as f32, out[1] as f32]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_level_is_minus_18() {
        let mut g = SignalGen::new(TestSignal::Sine1k, 48_000.0);
        let peak = (0..48_000).map(|_| g.next()[0].abs()).fold(0.0f32, f32::max);
        let db = 20.0 * peak.log10();
        assert!((db + 18.0).abs() < 0.05, "{db}");
    }

    #[test]
    fn pink_noise_is_bounded() {
        let mut g = SignalGen::new(TestSignal::PinkNoise, 48_000.0);
        let mut sq = 0.0f64;
        for _ in 0..96_000 {
            let x = g.next()[0] as f64;
            assert!(x.abs() < 1.0);
            sq += x * x;
        }
        let rms_db = 10.0 * (sq / 96_000.0).log10();
        assert!((rms_db + 20.0).abs() < 1.0, "{rms_db}");
    }
}
