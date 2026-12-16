//! Standalone app configuration, saved per profile in the Graticule config folder.

use graticule_core::net::DEFAULT_SERVER_PORT;
use graticule_core::settings::VizSettings;
use graticule_core::testsignal::TestSignal;
use graticule_core::tools::presets;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    /// Everything the computer plays (WASAPI loopback).
    System,
    Input,
    Server,
    Test,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::System => "System audio",
            SourceKind::Input => "Input device",
            SourceKind::Server => "Audio Server",
            SourceKind::Test => "Test signal",
        }
    }

    pub fn available() -> &'static [SourceKind] {
        if cfg!(windows) {
            &[SourceKind::System, SourceKind::Input, SourceKind::Server, SourceKind::Test]
        } else {
            &[SourceKind::Input, SourceKind::Server, SourceKind::Test]
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceConfig {
    pub kind: SourceKind,
    /// None follows the system default device.
    pub output_device: Option<String>,
    pub input_device: Option<String>,
    pub server_port: u16,
    pub server_lan: bool,
    /// Stream name to follow; None follows the most recently started stream.
    pub server_stream: Option<String>,
    pub test: TestSignal,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            kind: if cfg!(windows) { SourceKind::System } else { SourceKind::Input },
            output_device: None,
            input_device: None,
            server_port: DEFAULT_SERVER_PORT,
            server_lan: false,
            server_stream: None,
            test: TestSignal::Music,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub always_on_top: bool,
    /// Whole-window opacity (Windows).
    pub opacity: f32,
    /// Background opacity; meters stay opaque.
    pub background_alpha: f32,
    pub borderless: bool,
    pub position: Option<[f32; 2]>,
    pub size: [f32; 2],
    pub maximized: bool,
    pub start_fullscreen: bool,
    /// Pop-out windows get their own always-on-top state.
    pub popouts_on_top: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            always_on_top: false,
            opacity: 1.0,
            background_alpha: 1.0,
            borderless: false,
            position: None,
            size: [1100.0, 680.0],
            maximized: false,
            start_fullscreen: false,
            popouts_on_top: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub settings: VizSettings,
    pub source: SourceConfig,
    pub window: WindowConfig,
}

pub fn sanitize_profile(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    let s = s.trim().to_owned();
    if s.is_empty() {
        "default".to_owned()
    } else {
        s
    }
}

pub fn profiles_dir() -> PathBuf {
    presets::config_dir().join("app")
}

pub fn config_path(profile: &str) -> PathBuf {
    profiles_dir().join(format!("{}.json", sanitize_profile(profile)))
}

impl AppConfig {
    /// A missing or unreadable file gives defaults (with the user's default preset, if any).
    pub fn load(profile: &str) -> (Self, Option<String>) {
        let path = config_path(profile);
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<AppConfig>(&text) {
                Ok(c) => (c, None),
                Err(e) => (Self::fresh(), Some(format!("Could not read {}: {e}", path.display()))),
            },
            Err(_) => (Self::fresh(), None),
        }
    }

    fn fresh() -> Self {
        Self {
            settings: presets::default_settings(),
            ..Default::default()
        }
    }

    pub fn save(&self, profile: &str) -> Result<(), String> {
        let path = config_path(profile);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }
}

/// Picks a profile name that has no saved config yet ("window 2", "window 3", ...).
pub fn next_free_profile() -> String {
    (2..1000)
        .map(|i| format!("window {i}"))
        .find(|p| !config_path(p).exists())
        .unwrap_or_else(|| "window".to_owned())
}

pub fn list_profiles() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(profiles_dir())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter_map(|e| {
                    let p = e.path();
                    if p.extension()? == "json" {
                        Some(p.file_stem()?.to_string_lossy().into_owned())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip() {
        let mut c = AppConfig::default();
        c.source.kind = SourceKind::Server;
        c.window.opacity = 0.5;
        let s = serde_json::to_string(&c).unwrap();
        let back: AppConfig = serde_json::from_str(&s).unwrap();
        assert_eq!(back, c);
        let partial: AppConfig = serde_json::from_str(r#"{"window":{"borderless":true}}"#).unwrap();
        assert!(partial.window.borderless);
        assert_eq!(partial.window.opacity, 1.0);
    }

    #[test]
    fn profile_names_are_safe() {
        assert_eq!(sanitize_profile("../evil"), "___evil");
        assert_eq!(sanitize_profile("  "), "default");
    }
}
