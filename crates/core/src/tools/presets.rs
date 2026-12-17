//! Presets, custom themes and color maps stored as JSON in the user's config folder.

use crate::settings::VizSettings;
use crate::theme::{ColorMap, Theme};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Graticule")
}

pub fn presets_dir() -> PathBuf {
    config_dir().join("presets")
}

fn is_windows_reserved(name: &str) -> bool {
    let stem = name.trim_end_matches([' ', '.']);
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => {
            let bytes = upper.as_bytes();
            bytes.len() == 4 && (upper.starts_with("COM") || upper.starts_with("LPT")) && matches!(bytes[3], b'1'..=b'9')
        }
    }
}

/// Sanitizes a user-supplied name into a safe file stem on all platforms. Names that Windows
/// treats as devices (CON, NUL, COM1, ...) are prefixed with an underscore.
pub fn sanitize_file_stem(name: &str, extra_punctuation: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | ' ') || extra_punctuation.contains(c) { c } else { '_' })
        .collect();
    let mut s = s.trim().trim_end_matches([' ', '.']).to_owned();
    if is_windows_reserved(&s) {
        s.insert(0, '_');
    }
    s
}

fn sanitize(name: &str) -> String {
    sanitize_file_stem(name, "()")
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `path` via a uniquely named temporary file in the same folder and an atomic
/// rename, so a crash or concurrent reader never sees a half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let file_name = path.file_name().ok_or_else(|| "Path has no file name".to_owned())?;
    let mut tmp_name = file_name.to_os_string();
    tmp_name.push(format!(".{}.{}.tmp", std::process::id(), TMP_COUNTER.fetch_add(1, Ordering::Relaxed)));
    let tmp = path.with_file_name(tmp_name);
    if let Err(e) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

pub fn list_presets() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(presets_dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let p = e.path();
                    (p.extension().and_then(|x| x.to_str()) == Some("json"))
                        .then(|| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
                        .flatten()
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

pub fn preset_path(name: &str) -> PathBuf {
    presets_dir().join(format!("{}.json", sanitize(name)))
}

pub fn save_to(path: &Path, s: &VizSettings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    write_atomic(path, json.as_bytes())
}

pub fn load_from(path: &Path) -> Result<VizSettings, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| format!("Invalid preset: {e}"))
}

pub fn save_preset(name: &str, s: &VizSettings) -> Result<(), String> {
    if sanitize(name).is_empty() {
        return Err("Enter a preset name".into());
    }
    save_to(&preset_path(name), s)
}

pub fn load_preset(name: &str) -> Result<VizSettings, String> {
    load_from(&preset_path(name))
}

pub fn delete_preset(name: &str) -> Result<(), String> {
    std::fs::remove_file(preset_path(name)).map_err(|e| e.to_string())
}

/// Settings that new instances start with: the user's "Default" preset if one exists.
pub fn default_settings() -> VizSettings {
    load_preset("Default").unwrap_or_default()
}

pub fn has_default_preset() -> bool {
    preset_path("Default").exists()
}

pub fn load_custom_themes() -> Vec<Theme> {
    std::fs::read_to_string(config_dir().join("themes.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_custom_themes(t: &[Theme]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(t).map_err(|e| e.to_string())?;
    write_atomic(&config_dir().join("themes.json"), json.as_bytes())
}

pub fn load_custom_maps() -> Vec<ColorMap> {
    std::fs::read_to_string(config_dir().join("colormaps.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_custom_maps(m: &[ColorMap]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    write_atomic(&config_dir().join("colormaps.json"), json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_json() {
        let mut s = VizSettings::default();
        s.spectrum.slope = 3.0;
        s.layout.kind = crate::settings::LayoutKind::Grid;
        let path = std::env::temp_dir().join("graticule-preset-test.json");
        save_to(&path, &s).unwrap();
        let back = load_from(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(back, s);
    }

    #[test]
    fn partial_json_uses_defaults() {
        let s: VizSettings = serde_json::from_str(r#"{"spectrum":{"slope":1.5}}"#).unwrap();
        assert_eq!(s.spectrum.slope, 1.5);
        assert_eq!(s.spectrum.fft_size, crate::settings::SpectrumSettings::default().fft_size);
    }

    #[test]
    fn names_handle_reserved_and_invalid_characters() {
        assert_eq!(sanitize("CON"), "_CON");
        assert_eq!(sanitize("com1"), "_com1");
        assert_eq!(sanitize("LPT9 "), "_LPT9");
        assert_eq!(sanitize("COM10"), "COM10");
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("  "), "");
        assert_eq!(sanitize("My (preset)"), "My (preset)");
        assert_eq!(sanitize_file_stem("../evil", ""), "___evil");
    }

    #[test]
    fn atomic_write_replaces_existing_file() {
        let dir = std::env::temp_dir().join(format!("graticule-atomic-{}", std::process::id()));
        let path = dir.join("file.json");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name() != "file.json").collect();
        assert!(leftovers.is_empty(), "temporary files left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
