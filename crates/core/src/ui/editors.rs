//! Theme and color-map editors.

use super::UiState;
use crate::theme::{Backdrop, ColorMap, ColorStop, FontChoice, LogoStyle, Look, MeterStyle, PanelStyle, Skin, Theme, TitleCase, TitleStyle, VuFace};
use crate::tools::presets;
use egui::{pos2, vec2, Color32, Mesh, Rect, Response, RichText, Sense, Ui};

/// Paints a horizontal gradient preview.
pub fn gradient(ui: &mut Ui, map: &ColorMap, size: egui::Vec2) -> Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_gradient(ui.painter(), r, map);
    resp
}

fn paint_gradient(p: &egui::Painter, r: Rect, map: &ColorMap) {
    let mut mesh = Mesh::default();
    let n = 48;
    for i in 0..n {
        let t0 = i as f32 / n as f32;
        let t1 = (i + 1) as f32 / n as f32;
        let x0 = r.left() + t0 * r.width();
        let x1 = r.left() + t1 * r.width();
        super::draw::add_rect(&mut mesh, Rect::from_min_max(pos2(x0, r.top()), pos2(x1 + 0.5, r.bottom())), map.eval((t0 + t1) * 0.5));
    }
    p.add(mesh);
    p.rect_stroke(r, 2.0, super::draw::stroke(1.0, Color32::from_gray(80)), egui::StrokeKind::Inside);
}

/// Selectable list of the built-in and custom color maps.
pub fn color_map_choices(ui: &mut Ui, map: &mut ColorMap, st: &mut UiState) {
    let mut all = ColorMap::builtins();
    all.extend(st.custom_maps.iter().cloned());
    for m in all {
        ui.horizontal(|ui| {
            let selected = m.name == map.name && m.stops == map.stops;
            let g = gradient(ui, &m, vec2(64.0, 12.0));
            let l = ui.selectable_label(selected, &m.name);
            if g.clicked() || l.clicked() {
                *map = m.clone();
            }
        });
    }
}

/// Inline editor for a color map's stops, with saving to the custom map library.
pub fn color_map_editor(ui: &mut Ui, id: &str, map: &mut ColorMap, st: &mut UiState) {
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("map-pick")
                .selected_text(&map.name)
                .width(130.0)
                .show_ui(ui, |ui| color_map_choices(ui, map, st));
            let w = ui.available_width().clamp(60.0, 220.0);
            gradient(ui, map, vec2(w, 14.0));
        });
        egui::CollapsingHeader::new("Edit gradient").id_salt("edit").show(ui, |ui| {
            let mut remove = None;
            let n = map.stops.len();
            for (i, stop) in map.stops.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgba(&mut stop.color);
                    ui.add(egui::Slider::new(&mut stop.pos, 0.0..=1.0).show_value(true).fixed_decimals(2));
                    if n > 2 && ui.small_button("x").on_hover_text("Remove stop").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                map.stops.remove(i);
            }
            map.sort();
            ui.horizontal(|ui| {
                if ui.button("Add stop").clicked() {
                    // Insert in the widest gap.
                    let mut best = (0.0, 0.5);
                    for w in map.stops.windows(2) {
                        let gap = w[1].pos - w[0].pos;
                        if gap > best.0 {
                            best = (gap, (w[0].pos + w[1].pos) * 0.5);
                        }
                    }
                    let pos = best.1;
                    map.stops.push(ColorStop { pos, color: map.eval(pos) });
                    map.sort();
                }
                if ui.button("Reverse").clicked() {
                    for s in map.stops.iter_mut() {
                        s.pos = 1.0 - s.pos;
                    }
                    map.sort();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut map.name).desired_width(120.0));
                if ui.button("Save to library").clicked() {
                    let name = map.name.trim().to_owned();
                    if name.is_empty() || ColorMap::builtins().iter().any(|b| b.name == name) {
                        st.toast("Choose a name that isn't a built-in map");
                    } else {
                        st.custom_maps.retain(|m| m.name != name);
                        st.custom_maps.push(map.clone());
                        match presets::save_custom_maps(&st.custom_maps) {
                            Ok(()) => st.toast(format!("Saved color map \"{name}\"")),
                            Err(e) => st.toast(e),
                        }
                    }
                }
                if st.custom_maps.iter().any(|m| m.name == map.name) && ui.button("Delete").clicked() {
                    let name = map.name.clone();
                    st.custom_maps.retain(|m| m.name != name);
                    let _ = presets::save_custom_maps(&st.custom_maps);
                }
            });
        });
    });
}

fn color_row(ui: &mut Ui, label: &str, c: &mut Color32) {
    ui.label(label);
    ui.color_edit_button_srgba(c);
    ui.end_row();
}

fn pick<T: Copy + PartialEq>(ui: &mut Ui, id: &str, label: &str, value: &mut T, all: &[T], name: fn(T) -> &'static str) {
    ui.label(label);
    egui::ComboBox::from_id_salt(id).width(170.0).selected_text(name(*value)).show_ui(ui, |ui| {
        for &v in all {
            ui.selectable_value(value, v, name(v));
        }
    });
    ui.end_row();
}

/// Every part of the look, so styles can be mixed and matched.
fn look_editor(ui: &mut Ui, look: &mut Look) {
    egui::Grid::new("look-grid").num_columns(2).spacing(vec2(16.0, 5.0)).show(ui, |ui| {
        pick(ui, "look-panel", "Panels", &mut look.panel, PanelStyle::ALL, PanelStyle::label);
        pick(ui, "look-backdrop", "Backdrop", &mut look.backdrop, Backdrop::ALL, Backdrop::label);
        pick(ui, "look-title", "Module titles", &mut look.title, TitleStyle::ALL, TitleStyle::label);
        pick(ui, "look-case", "Title case", &mut look.title_case, TitleCase::ALL, TitleCase::label);
        pick(ui, "look-meters", "Level meters", &mut look.meters, MeterStyle::ALL, MeterStyle::label);
        if matches!(look.meters, MeterStyle::Segmented | MeterStyle::Ladder) {
            ui.label("Segment size");
            ui.add(egui::Slider::new(&mut look.segment, 2.0..=12.0).suffix(" pt"));
            ui.end_row();
        }
        pick(ui, "look-vu", "VU / PPM face", &mut look.vu_face, VuFace::ALL, VuFace::label);
        pick(ui, "look-logo", "Logo", &mut look.logo, LogoStyle::ALL, LogoStyle::label);
        pick(ui, "look-f-text", "Text font", &mut look.text_font, FontChoice::ALL, FontChoice::label);
        pick(ui, "look-f-title", "Title font", &mut look.title_font, FontChoice::ALL, FontChoice::label);
        pick(ui, "look-f-num", "Readout font", &mut look.number_font, FontChoice::ALL, FontChoice::label);
        pick(ui, "look-f-mono", "Small numbers font", &mut look.mono_font, FontChoice::ALL, FontChoice::label);
        ui.label("Glow");
        ui.add(egui::Slider::new(&mut look.glow, 0.0..=1.0));
        ui.end_row();
        ui.label("Grid strength");
        ui.add(egui::Slider::new(&mut look.grid_opacity, 0.0..=1.0));
        ui.end_row();
        ui.label("Panel spacing");
        ui.add(egui::Slider::new(&mut look.gap, 0.0..=16.0).suffix(" pt"));
        ui.end_row();
    });
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut look.hot_core, "White-hot traces");
        ui.checkbox(&mut look.scanlines, "Scanlines");
        ui.checkbox(&mut look.lcd_readouts, "LCD readouts");
        ui.checkbox(&mut look.motion, "Motion").on_hover_text("Blinking cursor, rolling scanlines and the live logo meter");
        ui.checkbox(&mut look.hover_fx, "Hover highlight");
    });
}
pub fn theme_editor(ui: &mut Ui, s: &mut crate::settings::VizSettings, st: &mut UiState) {
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.label("Theme");
        let mut all = Theme::builtins();
        all.extend(st.custom_themes.iter().cloned());
        for t in all {
            let selected = t.name == s.theme.name;
            let swatch = t.primary;
            let b = ui.add(egui::Button::new(RichText::new(&t.name).color(t.text)).fill(t.background).stroke(super::draw::stroke(if selected { 2.0 } else { 1.0 }, swatch)));
            if b.clicked() {
                picked = Some(t.clone());
            }
        }
    });
    if let Some(t) = picked {
        if st.link_look {
            s.apply_theme(t);
        } else {
            s.apply_colors(t);
        }
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("Style");
        let current = Skin::matching(&s.theme.look);
        egui::ComboBox::from_id_salt("mb-skin")
            .selected_text(current.map(|k| k.label()).unwrap_or("Custom"))
            .show_ui(ui, |ui| {
                for &k in Skin::ALL {
                    if ui.selectable_label(current == Some(k), k.label()).clicked() {
                        s.apply_style(k, st.link_look);
                    }
                }
            })
            .response
            .on_hover_text("A starting point for how panels, titles, meters and type are drawn. Change any part below.");
        ui.checkbox(&mut st.link_look, "Styles and themes switch together")
            .on_hover_text("When on, a style brings its colors and a theme brings its style. Turn off to mix and match.");
    });
    let theme = &mut s.theme;
    egui::CollapsingHeader::new("Customize look").default_open(true).show(ui, |ui| {
        look_editor(ui, &mut theme.look);
    });
    ui.add(egui::Slider::new(&mut theme.brightness, 0.2..=1.0).text("Brightness (D toggles dim)"));    ui.add(egui::Slider::new(&mut theme.line_width, 0.5..=4.0).text("Line width"));
    ui.add(egui::Slider::new(&mut theme.rounding, 0.0..=12.0).text("Corner radius"));
    ui.checkbox(&mut theme.show_borders, "Panel borders");
    egui::CollapsingHeader::new("Colors").default_open(false).show(ui, |ui| {
        egui::Grid::new("theme-colors").num_columns(2).spacing(vec2(16.0, 4.0)).show(ui, |ui| {
            color_row(ui, "Background", &mut theme.background);
            color_row(ui, "Panel", &mut theme.panel);
            color_row(ui, "Border", &mut theme.border);
            color_row(ui, "Grid", &mut theme.grid);
            color_row(ui, "Grid (major)", &mut theme.grid_strong);
            color_row(ui, "Text", &mut theme.text);
            color_row(ui, "Text (dim)", &mut theme.text_dim);
            color_row(ui, "Primary (mid / left)", &mut theme.primary);
            color_row(ui, "Secondary (right)", &mut theme.secondary);
            color_row(ui, "Tertiary (side / sidechain)", &mut theme.tertiary);
            color_row(ui, "Good", &mut theme.good);
            color_row(ui, "Warning", &mut theme.warn);
            color_row(ui, "Over / bad", &mut theme.bad);
            color_row(ui, "Low band", &mut theme.band_low);
            color_row(ui, "Mid band", &mut theme.band_mid);
            color_row(ui, "High band", &mut theme.band_high);
        });
    });
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut theme.name).desired_width(120.0));
        if ui.button("Save theme").clicked() {
            let name = theme.name.trim().to_owned();
            if name.is_empty() || Theme::builtins().iter().any(|b| b.name == name) {
                st.toast("Choose a name that isn't a built-in theme");
            } else {
                st.custom_themes.retain(|t| t.name != name);
                st.custom_themes.push(theme.clone());
                match presets::save_custom_themes(&st.custom_themes) {
                    Ok(()) => st.toast(format!("Saved theme \"{name}\"")),
                    Err(e) => st.toast(e),
                }
            }
        }
        if st.custom_themes.iter().any(|t| t.name == theme.name) && ui.button("Delete").clicked() {
            let name = theme.name.clone();
            st.custom_themes.retain(|t| t.name != name);
            let _ = presets::save_custom_themes(&st.custom_themes);
        }
    });
    ui.horizontal(|ui| {
        if ui.button("Copy theme").on_hover_text("Copy as JSON to share").clicked() {
            if let Ok(j) = serde_json::to_string_pretty(theme) {
                ui.ctx().copy_text(j);
                st.toast("Theme copied as JSON");
            }
        }
        ui.label(RichText::new("Paste a theme JSON:").weak());
        let id = egui::Id::new("mb-theme-paste");
        let mut text: String = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_default();
        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(120.0));
        if r.changed() {
            match serde_json::from_str::<Theme>(&text) {
                Ok(t) => {
                    *theme = t;
                    text.clear();
                    st.toast("Theme imported");
                }
                Err(_) => {}
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, text));
    });
}
