//! Loudness report: streaming-platform normalization preview and CSV / text export.

use crate::dsp::loudness::{LogEntry, LoudnessSnapshot};
use crate::settings::Platform;
use crate::util::{fmt_db, fmt_duration};
use std::fmt::Write;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct PlatformResult {
    pub name: String,
    pub target: f32,
    /// Gain the platform applies, dB.
    pub gain: f32,
    pub true_peak_after: f32,
    pub over_limit: bool,
    pub limit: f32,
}

pub fn platform_results(s: &LoudnessSnapshot, platforms: &[Platform]) -> Vec<PlatformResult> {
    platforms
        .iter()
        .map(|p| {
            let mut gain = if s.integrated.is_finite() { p.target_lufs - s.integrated } else { 0.0 };
            if !p.boosts {
                gain = gain.min(0.0);
            }
            let tp = s.true_peak + gain;
            PlatformResult {
                name: p.name.clone(),
                target: p.target_lufs,
                gain,
                true_peak_after: tp,
                over_limit: s.true_peak.is_finite() && tp > p.true_peak_limit,
                limit: p.true_peak_limit,
            }
        })
        .collect()
}

pub fn summary_text(title: &str, s: &LoudnessSnapshot, platforms: &[Platform]) -> String {
    let mut t = String::new();
    let _ = writeln!(t, "Graticule loudness report - {title}");
    let _ = writeln!(t, "Generated {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
    let _ = writeln!(t);
    let _ = writeln!(t, "Measured duration   {}", fmt_duration(s.measured_s as f64));
    let _ = writeln!(t, "Integrated          {} LUFS", fmt_db(s.integrated));
    let _ = writeln!(t, "Loudness range      {:.1} LU", s.range);
    let _ = writeln!(t, "Max momentary       {} LUFS", fmt_db(s.momentary_max));
    let _ = writeln!(t, "Max short-term      {} LUFS", fmt_db(s.short_term_max));
    let _ = writeln!(t, "Max true peak       {} dBTP", fmt_db(s.true_peak));
    let _ = writeln!(t, "Max sample peak     {} dBFS", fmt_db(s.sample_peak));
    let _ = writeln!(t, "PLR                 {} LU", fmt_db(s.plr()));
    let _ = writeln!(t);
    let _ = writeln!(t, "{:<24}{:>10}{:>10}{:>14}", "Platform", "Target", "Gain", "Peak after");
    for r in platform_results(s, platforms) {
        let _ = writeln!(
            t,
            "{:<24}{:>10}{:>10}{:>14}{}",
            r.name,
            format!("{:.0}", r.target),
            format!("{:+.1}", r.gain),
            fmt_db(r.true_peak_after),
            if r.over_limit { "  over limit" } else { "" }
        );
    }
    t
}

pub fn export_csv(path: &Path, log: &[LogEntry]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut t = String::from("time_s,momentary_lufs,short_term_lufs,integrated_lufs\n");
    let f = |v: f32| if v.is_finite() { format!("{v:.2}") } else { String::new() };
    for (i, e) in log.iter().enumerate() {
        let _ = writeln!(t, "{:.1},{},{},{}", i as f32 / 10.0, f(e.momentary), f(e.short_term), f(e.integrated));
    }
    std::fs::write(path, t).map_err(|e| e.to_string())
}
