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

#[cfg(test)]
mod tests {
    use super::*;

    fn platform(name: &str, target: f32, limit: f32, boosts: bool) -> Platform {
        Platform { name: name.to_owned(), target_lufs: target, true_peak_limit: limit, boosts }
    }

    fn snapshot(integrated: f32, true_peak: f32) -> LoudnessSnapshot {
        LoudnessSnapshot {
            momentary: integrated + 2.0,
            short_term: integrated + 1.0,
            integrated,
            range: 4.5,
            momentary_max: integrated + 3.0,
            short_term_max: integrated + 2.0,
            true_peak,
            sample_peak: true_peak + 0.5,
            measured_s: 61.5,
        }
    }

    #[test]
    fn platform_gains_respect_boost_switch_and_limits() {
        let s = snapshot(-18.0, -2.0);
        let platforms =
            [platform("Boost", -14.0, -1.0, true), platform("CutOnly", -14.0, -1.0, false), platform("QuietTarget", -24.0, -1.0, false)];
        let r = platform_results(&s, &platforms);
        assert_eq!(r.len(), 3);

        assert!((r[0].gain - 4.0).abs() < 1e-5);
        assert!((r[0].true_peak_after - 2.0).abs() < 1e-5);
        assert!(r[0].over_limit);

        assert_eq!(r[1].gain, 0.0);
        assert!((r[1].true_peak_after + 2.0).abs() < 1e-5);
        assert!(!r[1].over_limit);

        assert!((r[2].gain + 6.0).abs() < 1e-5);
        assert_eq!(r[2].limit, -1.0);

        // A quiet mix is only turned up by platforms that allow boosts.
        let quiet = snapshot(-30.0, -6.0);
        let r = platform_results(&quiet, &[platform("Boost", -14.0, -1.0, true), platform("CutOnly", -14.0, -1.0, false)]);
        assert!((r[0].gain - 16.0).abs() < 1e-5);
        assert_eq!(r[1].gain, 0.0);
    }

    #[test]
    fn non_finite_snapshot_does_not_produce_garbage_results() {
        let s = snapshot(f32::NEG_INFINITY, -3.0);
        let r = platform_results(&s, &[platform("A", -14.0, -1.0, true)]);
        assert_eq!(r[0].gain, 0.0);
        assert!((r[0].true_peak_after + 3.0).abs() < 1e-5);
        assert!(!r[0].over_limit);

        let s = snapshot(-16.0, f32::INFINITY);
        let r = platform_results(&s, &[platform("A", -14.0, -1.0, false)]);
        assert!(!r[0].over_limit);
    }

    #[test]
    fn summary_lists_measurements_and_over_limit_platforms() {
        let s = snapshot(-18.0, -2.0);
        let platforms = [platform("Boost", -14.0, -1.0, true), platform("CutOnly", -14.0, -1.0, false)];
        let text = summary_text("Mix.wav", &s, &platforms);
        assert!(text.contains("Mix.wav"));
        assert!(text.contains("Integrated"));
        assert!(text.contains("-18.0 LUFS"));
        assert!(text.contains("Boost"));
        assert!(text.contains("over limit"));
        assert_eq!(text.matches("over limit").count(), 1);
    }

    #[test]
    fn csv_export_writes_values_and_blank_non_finite_fields() {
        let log = [
            LogEntry { momentary: -10.25, short_term: -11.5, integrated: -12.0 },
            LogEntry { momentary: f32::NEG_INFINITY, short_term: -11.0, integrated: -12.0 },
        ];
        let path = std::env::temp_dir().join(format!("graticule-report-{}.csv", std::process::id()));
        export_csv(&path, &log).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "time_s,momentary_lufs,short_term_lufs,integrated_lufs");
        assert_eq!(lines[1], "0.0,-10.25,-11.50,-12.00");
        assert_eq!(lines[2], "0.1,,-11.00,-12.00");
    }
}
