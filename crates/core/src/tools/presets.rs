//! Presets, custom themes and color maps stored as JSON in the user's config folder.

use crate::settings::VizSettings;
use crate::theme::{ColorMap, Theme};
use std::path::{Path, PathBuf};

pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Graticule")
}

pub fn presets_dir() -> PathBuf {
    config_dir().join("presets")
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() || " -_()".contains(c) { c } else { '_' })
        .collect::<String>()
        .trim()
        .to_owned()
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
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| e.to_string())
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
    std::fs::read_to_string(config_dir().join("themes.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_custom_themes(t: &[Theme]) -> Result<(), String> {
    std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(t).map_err(|e| e.to_string())?;
    std::fs::write(config_dir().join("themes.json"), json).map_err(|e| e.to_string())
}

pub fn load_custom_maps() -> Vec<ColorMap> {
    std::fs::read_to_string(config_dir().join("colormaps.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_custom_maps(m: &[ColorMap]) -> Result<(), String> {
    std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(m).map_err(|e| e.to_string())?;
    std::fs::write(config_dir().join("colormaps.json"), json).map_err(|e| e.to_string())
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
}
