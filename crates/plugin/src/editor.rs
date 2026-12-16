//! Plugin editor: hosts the shared Graticule interface in the plugin window.

use crate::{peer_name, GraticuleParams, ServerConfig, Shared, Variant};
use graticule_core::egui::{self, vec2, RichText, Ui};
use graticule_core::net::ServerStream;
use graticule_core::settings::VizSettings;
use graticule_core::ui::{EnvInfo, HostKind, HostRequest, HostUi, Viz};
use nih_plug::prelude::Editor;
use nih_plug_egui::create_egui_editor;
use nih_plug_egui::resizable_window::ResizableWindow;
use std::sync::atomic::Ordering;
use std::sync::Arc;

struct PluginHost {
    shared: Arc<Shared>,
    params: Arc<GraticuleParams>,
    server: bool,
    plugin_name: &'static str,
}

impl PluginHost {
    fn restart_server(&self, cfg: &ServerConfig) {
        let mut server = self.shared.server.lock().unwrap();
        let mut slot = self.shared.net.lock().unwrap();
        if cfg.enabled {
            let target = cfg.target(&self.shared.peer.name());
            match server.as_ref() {
                Some(s) => {
                    if let Ok(mut t) = s.target.lock() {
                        *t = target;
                    }
                }
                None => {
                    let (stream, producer) = ServerStream::start(self.shared.src.clone(), target);
                    slot.pending = Some(Some(producer));
                    *server = Some(stream);
                }
            }
        } else if server.is_some() {
            slot.pending = Some(None);
            *server = None;
        }
    }
}

impl HostUi for PluginHost {
    fn toolbar(&mut self, ui: &mut Ui) {
        if !self.server {
            return;
        }
        let cfg = self.params.server.read().map(|c| c.clone()).unwrap_or_default();
        let server = self.shared.server.lock().unwrap();
        let (text, color, tip) = match server.as_ref() {
            None => ("SERVER OFF".to_owned(), egui::Color32::GRAY, "Streaming is disabled. Enable it in Settings > Audio Server.".to_owned()),
            Some(s) => {
                let err = s.error.lock().ok().and_then(|e| e.clone());
                match err {
                    Some(e) => ("SERVER ERROR".to_owned(), egui::Color32::from_rgb(230, 80, 70), e),
                    None if s.sending.load(Ordering::Relaxed) => (
                        format!("STREAMING > {}:{}", cfg.host, cfg.port),
                        egui::Color32::from_rgb(90, 210, 120),
                        "Open the Graticule app and choose this stream as the source.".to_owned(),
                    ),
                    None => ("SERVER IDLE".to_owned(), egui::Color32::from_rgb(230, 190, 80), "Waiting for audio".to_owned()),
                }
            }
        };
        ui.label(RichText::new(text).size(10.5).color(color)).on_hover_text(tip);
    }

    fn settings_tab_name(&self) -> Option<&'static str> {
        if self.server {
            Some("Audio Server")
        } else {
            None
        }
    }

    fn settings_tab(&mut self, ui: &mut Ui, _s: &mut VizSettings) {
        let mut cfg = self.params.server.read().map(|c| c.clone()).unwrap_or_default();
        let before = cfg.clone();
        ui.label(
            RichText::new(
                "Streams this track's audio to the Graticule standalone app, so you can meter it in a separate, \
                 always-on-top window (or on another computer on your network).",
            )
            .weak()
            .size(11.0),
        );
        ui.add_space(6.0);
        egui::Grid::new("server").num_columns(2).spacing(vec2(14.0, 6.0)).show(ui, |ui| {
            ui.label("");
            ui.checkbox(&mut cfg.enabled, "Stream audio");
            ui.end_row();
            ui.label("Stream name");
            ui.add(egui::TextEdit::singleline(&mut cfg.name).hint_text(self.shared.peer.name()).desired_width(170.0));
            ui.end_row();
            ui.label("Destination");
            ui.add(egui::TextEdit::singleline(&mut cfg.host).desired_width(170.0));
            ui.end_row();
            ui.label("Port");
            ui.add(egui::DragValue::new(&mut cfg.port).range(1024..=65535));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("This computer").clicked() {
                cfg.host = "127.0.0.1".into();
            }
            if ui.button("Default port").clicked() {
                cfg.port = graticule_core::net::DEFAULT_SERVER_PORT;
            }
        });
        ui.label(
            RichText::new("For another computer, enter its IP address and enable \"Accept streams from the network\" in the app.")
                .weak()
                .size(11.0),
        );
        if cfg != before {
            self.restart_server(&cfg);
            if let Ok(mut c) = self.params.server.write() {
                *c = cfg;
            }
        }
    }
}

struct EditorState {
    viz: Viz,
    host: PluginHost,
}

pub fn create<V: Variant>(params: Arc<GraticuleParams>, shared: Arc<Shared>) -> Option<Box<dyn Editor>> {
    let egui_state = params.editor_state.clone();
    let state = EditorState {
        viz: Viz::new(),
        host: PluginHost {
            shared: shared.clone(),
            params: params.clone(),
            server: V::SERVER,
            plugin_name: V::NAME,
        },
    };
    create_egui_editor(
        params.editor_state.clone(),
        state,
        |_ctx, state| {
            let shared = &state.host.shared;
            state.viz.set_own_peer(Some(shared.peer.id));
            state.viz.on_open(&shared.src);
        },
        move |ctx, _setter, state| {
            let mut s = params.settings.read().map(|s| s.clone()).unwrap_or_default();
            let before = s.clone();
            let shared = state.host.shared.clone();
            shared.peer.set_name(&peer_name(&s, state.host.plugin_name, shared.peer.id));
            shared.peer.set_color(s.general.instance_color);
            if let Ok(mut slot) = shared.net.try_lock() {
                slot.retired.take();
            }
            let channels = shared.src.channels();
            let sc = if shared.src.has_sidechain.load(Ordering::Relaxed) { ", sidechain active" } else { "" };
            let env = EnvInfo {
                host: HostKind::Plugin,
                can_monitor: true,
                native_popouts: false,
                source_label: format!("Plugin input, {channels} channel{}{sc}", if channels == 1 { "" } else { "s" }),
                plugin_name: state.host.plugin_name.to_owned(),
            };
            ResizableWindow::new("graticule-window")
                .min_size(vec2(260.0, 160.0))
                .show(ctx, egui_state.as_ref(), |ui| {
                    state.viz.ui(ui, &mut s, &shared.src, &env, &mut state.host);
                });
            for req in state.viz.take_host_requests() {
                let what = match req {
                    HostRequest::ToggleFullscreen => "Fullscreen",
                    HostRequest::Screenshot => "Screenshots",
                    HostRequest::ToggleAlwaysOnTop => "Always on top",
                };
                state.viz.toast(format!("{what} is available in the standalone app"));
            }
            if s != before {
                if let Ok(mut w) = params.settings.write() {
                    *w = s;
                }
            }
        },
    )
}
