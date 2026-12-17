//! The complete Graticule interface. Hosts (plugin editor, standalone app) call [`Viz::ui`] once
//! per frame with the persisted settings and the audio source.

mod chrome;
pub mod draw;
mod editors;
mod layout;
mod meters;
mod modules;
mod scope;
mod settings_ui;
mod shortcuts;
mod spectrogram;
mod spectrum;
mod stereo;
pub mod style;
mod waveform;

use crate::analysis::Analyzer;
use crate::net::{OscConfig, OscSender};
use crate::settings::{LayoutKind, ModuleKind, VizSettings};
use crate::tap::{SourceShared, FLAG_PAUSE_WHEN_STOPPED, FLAG_RESET_ON_PLAY};
use crate::theme::{ColorMap, FontChoice, Theme};
use crate::tools::offline::{FileReport, Job};
use crate::tools::{dragout, presets, recorder};
use draw::Pal;
use egui::{vec2, Rect, Ui};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

pub use settings_ui::SettingsTab;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKind {
    Plugin,
    App,
}

/// What the host can do; passed every frame.
#[derive(Clone, Debug)]
pub struct EnvInfo {
    pub host: HostKind,
    /// Listen modes / audition / normalized playback change the plugin output.
    pub can_monitor: bool,
    /// The host shows popped-out modules in native windows (otherwise floating panels).
    pub native_popouts: bool,
    pub source_label: String,
    pub plugin_name: String,
    /// Standalone window background opacity (1.0 = opaque).
    pub background_alpha: f32,
}

/// Optional host capabilities the interface can offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostCapability {
    Fullscreen,
    Screenshot,
    AlwaysOnTop,
}

/// Host-specific additions to the interface.
pub trait HostUi {
    fn toolbar(&mut self, _ui: &mut Ui) {}
    fn settings_tab_name(&self) -> Option<&'static str> {
        None
    }
    fn settings_tab(&mut self, _ui: &mut Ui, _s: &mut VizSettings) {}
    /// Whether the host can fulfill requests for this capability.
    fn supports(&self, _capability: HostCapability) -> bool {
        false
    }
}

pub struct NoHost;
impl HostUi for NoHost {}

/// Requests for the host.
#[derive(Clone, Debug, PartialEq)]
pub enum HostRequest {
    ToggleFullscreen,
    Screenshot,
    ToggleAlwaysOnTop,
}

impl HostRequest {
    pub fn capability(&self) -> HostCapability {
        match self {
            HostRequest::ToggleFullscreen => HostCapability::Fullscreen,
            HostRequest::Screenshot => HostCapability::Screenshot,
            HostRequest::ToggleAlwaysOnTop => HostCapability::AlwaysOnTop,
        }
    }
}

/// Transient interface state (never persisted).
pub struct UiState {
    pub show_settings: bool,
    pub settings_tab: SettingsTab,
    pub frozen: Vec<ModuleKind>,
    pub maximized: Option<ModuleKind>,
    pub status: Option<(String, Instant)>,
    pub offline: Option<Job>,
    pub offline_report: Option<FileReport>,
    pub preset_name: String,
    pub presets: Vec<String>,
    pub custom_themes: Vec<Theme>,
    pub custom_maps: Vec<ColorMap>,
    pub show_shortcuts: bool,
    pub host_requests: Vec<HostRequest>,
    pub audition: bool,
    pub toolbar_peek: bool,
    pub snapshot_count: usize,
    pub map_edit: usize,
    pub new_ref_line: f32,
    pub drag_error: Option<String>,
    /// Picking a style also picks its colors, and picking a theme also picks its style.
    pub link_look: bool,
    pub(crate) spectrogram_tex: spectrogram::SpectrogramTexture,
}

impl UiState {
    pub fn toast(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    pub fn is_frozen(&self, m: ModuleKind) -> bool {
        self.frozen.contains(&m)
    }

    pub fn toggle_freeze(&mut self, m: ModuleKind) {
        if let Some(i) = self.frozen.iter().position(|&f| f == m) {
            self.frozen.remove(i);
        } else {
            self.frozen.push(m);
        }
    }
}

/// Everything a module needs to draw itself.
pub struct ModuleCtx<'a> {
    pub an: &'a mut Analyzer,
    pub s: &'a mut VizSettings,
    pub pal: &'a Pal,
    pub src: &'a SourceShared,
    pub env: &'a EnvInfo,
    pub st: &'a mut UiState,
    pub module: ModuleKind,
}

impl ModuleCtx<'_> {
    pub fn frozen(&self) -> bool {
        self.st.frozen.contains(&self.module)
    }

    pub fn hover_enabled(&self) -> bool {
        self.s.general.hover_readouts
    }
}

pub struct Viz {
    pub analyzer: Analyzer,
    pub st: UiState,
    osc: Option<OscSender>,
    clip_exports: Vec<recorder::ClipExport>,
    last_analysis: Option<Instant>,
    style_key: Option<(Theme, f32)>,
    synced_settings: bool,
    font_key: Option<[FontChoice; 4]>,
    font_pass: u64,
    fonts_ok: bool,
    time: f32,
}

impl Default for Viz {
    fn default() -> Self {
        Self::new()
    }
}

impl Viz {
    pub fn new() -> Self {
        Self {
            analyzer: Analyzer::new(),
            st: UiState {
                show_settings: false,
                settings_tab: SettingsTab::General,
                frozen: Vec::new(),
                maximized: None,
                status: None,
                offline: None,
                offline_report: None,
                preset_name: String::new(),
                presets: presets::list_presets(),
                custom_themes: presets::load_custom_themes(),
                custom_maps: presets::load_custom_maps(),
                show_shortcuts: false,
                host_requests: Vec::new(),
                audition: false,
                toolbar_peek: false,
                snapshot_count: 0,
                map_edit: 0,
                new_ref_line: 1000.0,
                drag_error: None,
                link_look: true,
                spectrogram_tex: spectrogram::SpectrogramTexture::default(),
            },
            osc: None,
            clip_exports: Vec::new(),
            last_analysis: None,
            style_key: None,
            synced_settings: false,
            font_key: None,
            font_pass: 0,
            fonts_ok: false,
            time: 0.0,
        }
    }

    /// Call when the window opens.
    pub fn on_open(&mut self, src: &SourceShared) {
        self.analyzer.flush(src);
        self.style_key = None;
        self.font_key = None;
    }

    pub fn set_own_peer(&mut self, id: Option<u64>) {
        self.analyzer.own_peer = id;
    }

    /// Pushes settings that the audio thread needs.
    fn sync_tap(&mut self, s: &VizSettings, src: &SourceShared) {
        src.trim_db.store(s.general.input_trim_db, Ordering::Relaxed);
        src.set_flag(FLAG_PAUSE_WHEN_STOPPED, s.loudness.pause_when_stopped);
        src.set_flag(FLAG_RESET_ON_PLAY, s.loudness.reset_on_play);
        let o = &s.general.osc;
        let name = s.general.instance_name.trim();
        let prefix = if name.is_empty() {
            "/graticule".to_owned()
        } else {
            format!("/graticule/{}", name.replace([' ', '/', '#', '*', ',', '?', '[', ']', '{', '}'], "_"))
        };
        let cfg = OscConfig { enabled: o.enabled, host: o.host.clone(), port: o.port, rate_hz: o.rate_hz, prefix };
        if o.enabled && self.osc.is_none() {
            self.osc = Some(OscSender::start(cfg.clone()));
        }
        if let Some(osc) = &self.osc {
            let mut c = crate::lock(&osc.config);
            if *c != cfg {
                *c = cfg;
            }
        }
        self.synced_settings = true;
    }

    /// Attach the OSC sender to a source (so it runs even while the editor is closed, the host
    /// can keep the `Viz` alive).
    pub fn osc_source(&mut self, src: &Arc<SourceShared>) {
        if let Some(osc) = &self.osc {
            let mut s = crate::lock(&osc.source);
            if s.as_ref().map(|x| !Arc::ptr_eq(x, src)).unwrap_or(true) {
                *s = Some(src.clone());
            }
        }
    }

    pub fn osc_sent(&self) -> Option<u32> {
        self.osc.as_ref().map(|o| o.sent.load(Ordering::Relaxed))
    }

    /// Modules that need analysis this frame.
    pub fn visible_modules(&self, s: &VizSettings) -> Vec<ModuleKind> {
        if let Some(m) = self.st.maximized {
            let mut v = vec![m];
            v.extend(s.layout.popped_out.iter().copied());
            return v;
        }
        let mut v = s.layout_modules();
        if s.layout.kind == LayoutKind::Single {
            v = vec![s.layout.single];
            v.extend(s.layout.popped_out.iter().copied());
        }
        v
    }

    /// Draws the whole interface into `ui` (the full window area).
    pub fn ui(&mut self, ui: &mut Ui, s: &mut VizSettings, src: &Arc<SourceShared>, env: &EnvInfo, host: &mut dyn HostUi) {
        let ctx = ui.ctx().clone();
        self.time = ctx.input(|i| i.time) as f32;
        self.apply_style(&ctx, s, env.background_alpha);
        if s.general.link_time_spans {
            s.spectrogram.time_span_s = s.waveform.time_span_s;
        }
        self.sync_tap(s, src);
        self.osc_source(src);
        self.shortcuts(&ctx, s, src, host);
        let mut i = 0;
        while i < self.clip_exports.len() {
            if let Some(result) = self.clip_exports[i].try_take() {
                self.clip_exports.swap_remove(i);
                match result {
                    Ok(path) => {
                        self.analyzer.recorder.last_saved = Some(path.clone());
                        self.st.toast(format!("Saved {}", path.display()));
                        dragout::reveal(&path);
                    }
                    Err(e) => self.st.toast(format!("Clip save failed: {e}")),
                }
            } else {
                i += 1;
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).next());
        if let Some(path) = dropped {
            if self.st.offline.is_none() {
                self.st.toast(format!("Analyzing {}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
                self.st.offline = Some(Job::start(path));
            }
        }
        if let Some(job) = &self.st.offline {
            if let Some(r) = job.take_result() {
                let as_target = job.as_target;
                match r {
                    Ok(rep) => {
                        if as_target && rep.spectrum.len() == crate::dsp::GRID_N {
                            s.spectrum.target = Some(crate::settings::Curve {
                                name: rep.name.clone(),
                                db: rep.spectrum.clone(),
                                visible: true,
                                color: Pal::new(&s.theme).warn,
                            });
                            s.spectrum.show_target = true;
                            self.st.toast(format!("Target set from {}", rep.name));
                        } else {
                            self.st.toast(format!("Analyzed {}", rep.name));
                        }
                        self.st.offline_report = Some(rep);
                    }
                    Err(e) => self.st.toast(format!("Analysis failed: {e}")),
                }
                self.st.offline = None;
            }
            ctx.request_repaint();
        }

        let visible = self.visible_modules(s);
        let fps = s.general.fps_limit;
        let due = fps <= 0.0 || self.last_analysis.map(|t| t.elapsed().as_secs_f32() >= 0.92 / fps).unwrap_or(true);
        if due {
            self.last_analysis = Some(Instant::now());
            self.analyzer.update(src, s, &visible, &self.st.frozen);
        }

        let pal = self.pal(&s.theme).with_background_alpha(env.background_alpha);
        let full = ui.max_rect();
        draw::background(ui.painter(), full, &pal);
        let margin = pal.look.gap.clamp(0.0, 24.0);
        let mut body = full.shrink(margin);

        let pointer_top = ctx.input(|i| i.pointer.hover_pos()).map(|p| full.contains(p) && p.y < full.top() + 28.0).unwrap_or(false);
        let show_bar = s.general.show_toolbar || pointer_top || self.st.toolbar_peek;
        if show_bar {
            let (bar, rest) = draw::split_top(body, 24.0, margin.max(3.0));
            draw::toolbar_strip(ui.painter(), bar, &pal);
            self.toolbar(ui, bar, s, src, env, host, &pal);
            if s.general.show_toolbar {
                body = rest;
            }
        }

        layout::draw_layout(self, ui, body, s, src, env, &pal);

        if !env.native_popouts {
            let mut i = 0;
            while i < s.layout.popped_out.len() {
                let m = s.layout.popped_out[i];
                let mut open = true;
                egui::Window::new(m.label())
                    .id(egui::Id::new(("graticule-popout", m as u8)))
                    .open(&mut open)
                    .resizable(true)
                    .default_size(vec2(420.0, 300.0))
                    .frame(egui::Frame::window(&ctx.style()).inner_margin(4.0))
                    .show(&ctx, |ui| {
                        let (rect, _) = ui.allocate_exact_size(ui.available_size().max(vec2(160.0, 100.0)), egui::Sense::hover());
                        self.module_ui(ui, rect, m, s, src, env, &pal);
                    });
                if open {
                    i += 1;
                } else {
                    s.layout.popped_out.retain(|&x| x != m);
                }
            }
        }

        if self.st.show_settings {
            settings_ui::window(self, &ctx, s, src, env, host);
        }
        if self.st.show_shortcuts {
            settings_ui::shortcuts_window(&ctx, &mut self.st.show_shortcuts, host);
        }
        self.overlays(ui, full, s, src, &pal);
        if s.general.fps_limit > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(1.0 / s.general.fps_limit.max(1.0)));
        } else {
            ctx.request_repaint();
        }
    }

    /// Draws one module (used by the layouts and by native pop-out windows).
    #[allow(clippy::too_many_arguments)]
    pub fn module_ui(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        module: ModuleKind,
        s: &mut VizSettings,
        src: &SourceShared,
        env: &EnvInfo,
        pal: &Pal,
    ) {
        layout::module_frame(self, ui, rect, module, s, src, env, pal, None);
    }

    /// Takes requests for the host (fullscreen, screenshots, ...).
    pub fn take_host_requests(&mut self) -> Vec<HostRequest> {
        std::mem::take(&mut self.st.host_requests)
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.st.toast(msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn host_requests_map_to_their_capabilities() {
        assert_eq!(HostRequest::ToggleFullscreen.capability(), HostCapability::Fullscreen);
        assert_eq!(HostRequest::Screenshot.capability(), HostCapability::Screenshot);
        assert_eq!(HostRequest::ToggleAlwaysOnTop.capability(), HostCapability::AlwaysOnTop);
    }

    #[test]
    fn no_host_supports_no_optional_capability() {
        let host = NoHost;
        assert!(!host.supports(HostCapability::Fullscreen));
        assert!(!host.supports(HostCapability::Screenshot));
        assert!(!host.supports(HostCapability::AlwaysOnTop));
        assert!(host.settings_tab_name().is_none());
    }

    #[test]
    fn background_alpha_tints_only_the_standalone_palette() {
        let base = Pal::new(&Theme::default());
        let opaque = base.clone().with_background_alpha(1.0);
        assert_eq!(opaque.bg, base.bg);
        assert_eq!(opaque.panel, base.panel);

        let dim = base.clone().with_background_alpha(0.2);
        assert_ne!(dim.bg, base.bg);
        assert_eq!(dim.bg.a(), (0.2f32 * 255.0) as u8);
        // Panels stay readable even at very low background opacity.
        assert_eq!(dim.panel.a(), (0.35f32 * 255.0) as u8);
        // The persisted theme itself is untouched.
        let again = Pal::new(&Theme::default());
        assert_eq!(again.bg, base.bg);
    }
}
