//! Built-in test signal for developing the editor without a DAW (`--features demo`).

use std::f64::consts::TAU;

pub struct DemoSignal {
    t: f64,
    kick_phase: f64,
    seed: u32,
}

impl DemoSignal {
    pub fn new() -> Self {
        Self {
            t: 0.0,
            kick_phase: 0.0,
            seed: 0x1234_5678,
        }
    }

    fn noise(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f64 / u32::MAX as f64 * 2.0 - 1.0
    }

    pub fn next(&mut self, sample_rate: f32) -> [f32; 2] {
        let dt = 1.0 / sample_rate as f64;
        self.t += dt;
        let t = self.t;

        let beat = (t * 2.0).fract();
        let kick_env = (-beat * 7.0).exp();
        self.kick_phase += TAU * (45.0 + 110.0 * (-beat * 35.0).exp()) * dt;
        let kick = self.kick_phase.sin() * kick_env * 0.55;

        let hat_env = (-(t * 8.0 + 0.5).fract() * 45.0).exp();
        let hat_l = self.noise() * hat_env * 0.12;
        let hat_r = self.noise() * hat_env * 0.12;

        let lfo = (TAU * 0.2 * t).sin();
        let chord: f64 = [220.0, 277.18, 329.63, 440.0]
            .iter()
            .map(|f| (TAU * f * t).sin())
            .sum::<f64>()
            * 0.05;
        let chord_r: f64 = [220.0, 277.18, 329.63, 440.0]
            .iter()
            .map(|f| (TAU * f * t + 0.6).sin())
            .sum::<f64>()
            * 0.05;
        let lead = (TAU * 880.0 * t + 3.0 * (TAU * 5.0 * t).sin()).sin() * 0.04;

        let l = kick + chord * (1.0 + 0.4 * lfo) + hat_l + lead * 0.6;
        let r = kick + chord_r * (1.0 - 0.4 * lfo) + hat_r + lead;
        [l as f32, r as f32]
    }
}
