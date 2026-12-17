use super::{HostCapability, HostRequest, HostUi, Viz};
use crate::settings::{LayoutKind, ModuleKind, VizSettings};
use crate::tap::SourceShared;
use crate::tools::presets;
use egui::Key;
use std::sync::atomic::Ordering;

impl Viz {
    pub(super) fn shortcuts(&mut self, ctx: &egui::Context, s: &mut VizSettings, src: &SourceShared, host: &dyn HostUi) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (pressed, mods) = ctx.input(|i| {
            let keys = [
                Key::S,
                Key::R,
                Key::F,
                Key::T,
                Key::P,
                Key::H,
                Key::C,
                Key::D,
                Key::Escape,
                Key::F1,
                Key::Num1,
                Key::Num2,
                Key::Num3,
                Key::Num4,
                Key::Num5,
                Key::Num6,
                Key::Tab,
                Key::F11,
                Key::K,
                Key::Questionmark,
            ];
            (keys.iter().copied().filter(|k| i.key_pressed(*k)).collect::<Vec<_>>(), i.modifiers)
        });
        for k in pressed {
            match k {
                Key::S if mods.command => {
                    let name = if self.st.preset_name.is_empty() { "Default".to_owned() } else { self.st.preset_name.clone() };
                    match presets::save_preset(&name, s) {
                        Ok(()) => {
                            self.st.presets = presets::list_presets();
                            self.st.toast(format!("Saved preset \"{name}\""));
                        }
                        Err(e) => self.st.toast(e),
                    }
                }
                Key::S => self.st.show_settings = !self.st.show_settings,
                Key::R => {
                    src.loudness.request_reset();
                    self.analyzer.levels.reset();
                    self.analyzer.spectrum.reset_peaks();
                    self.st.toast("Loudness and peaks reset");
                }
                Key::F => {
                    if self.st.frozen.is_empty() {
                        self.st.frozen = ModuleKind::ALL.to_vec();
                    } else {
                        self.st.frozen.clear();
                    }
                }
                Key::T => s.general.show_toolbar = !s.general.show_toolbar,
                Key::P => s.general.show_perf = !s.general.show_perf,
                Key::H => {
                    self.analyzer.spectrum.reset_peaks();
                    self.analyzer.levels.reset();
                }
                Key::C => {
                    self.analyzer.levels.clipped = [false; 2];
                    src.clear_clips.store(true, Ordering::Relaxed);
                }
                Key::D => s.theme.brightness = if s.theme.brightness < 0.99 { 1.0 } else { 0.45 },
                Key::Escape => {
                    if self.st.show_settings {
                        self.st.show_settings = false;
                    } else if self.st.maximized.is_some() {
                        self.st.maximized = None;
                    } else {
                        self.st.frozen.clear();
                    }
                }
                Key::F1 | Key::Questionmark | Key::K => self.st.show_shortcuts = !self.st.show_shortcuts,
                Key::Num1 => s.layout.kind = LayoutKind::Studio,
                Key::Num2 => s.layout.kind = LayoutKind::Quad,
                Key::Num3 => s.layout.kind = LayoutKind::Horizontal,
                Key::Num4 => s.layout.kind = LayoutKind::Vertical,
                Key::Num5 => s.layout.kind = LayoutKind::Grid,
                Key::Num6 => s.layout.kind = LayoutKind::Single,
                Key::Tab if s.layout.kind == LayoutKind::Single => {
                    let all = ModuleKind::ALL;
                    let i = all.iter().position(|&m| m == s.layout.single).unwrap_or(0);
                    let n = all.len();
                    s.layout.single = all[if mods.shift { (i + n - 1) % n } else { (i + 1) % n }];
                }
                Key::F11 if host.supports(HostCapability::Fullscreen) => {
                    self.st.host_requests.push(HostRequest::ToggleFullscreen);
                }
                _ => {}
            }
        }
    }
}
