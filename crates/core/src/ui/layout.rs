//! Layouts, splitters and the frame around each module (hover controls, context menu,
//! freeze / maximize / pop-out).

use super::draw::{self, Pal};
use super::{modules, EnvInfo, ModuleCtx, Viz};
use crate::settings::{LayoutKind, ModuleKind, Slot, VizSettings};
use crate::tap::SourceShared;
use egui::{pos2, vec2, Align2, CursorIcon, Id, Rect, Response, Sense, Ui};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SlotRef {
    StudioTop,
    StudioMain,
    StudioSide,
    StudioRight,
    Quad(usize),
    Bar(usize),
    Grid(usize),
    Single,
}

fn splitter(ui: &mut Ui, id: Id, rect: Rect, vertical_line: bool, pal: &Pal) -> f32 {
    let resp = ui.interact(rect, id, Sense::drag());
    let resp = resp.on_hover_cursor(if vertical_line { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
    if resp.hovered() || resp.dragged() {
        let c = rect.center();
        let line = if vertical_line {
            [pos2(c.x, rect.top() + 4.0), pos2(c.x, rect.bottom() - 4.0)]
        } else {
            [pos2(rect.left() + 4.0, c.y), pos2(rect.right() - 4.0, c.y)]
        };
        ui.painter().line_segment(line, draw::stroke(2.0, draw::with_alpha(pal.primary, 0.7)));
    }
    let d = resp.drag_delta();
    if vertical_line {
        d.x
    } else {
        d.y
    }
}

fn slot_module(s: &VizSettings, slot: SlotRef) -> Option<ModuleKind> {
    let l = &s.layout;
    match slot {
        SlotRef::StudioTop => Some(l.studio_top),
        SlotRef::StudioMain => Some(l.studio_main),
        SlotRef::StudioSide => Some(l.studio_side),
        SlotRef::StudioRight => Some(l.studio_right),
        SlotRef::Quad(i) => l.quad.get(i).copied(),
        SlotRef::Bar(i) => l.bar.get(i).map(|s| s.module),
        SlotRef::Grid(i) => l.grid.get(i).copied().flatten(),
        SlotRef::Single => Some(l.single),
    }
}

fn set_slot(s: &mut VizSettings, slot: SlotRef, m: ModuleKind) {
    let l = &mut s.layout;
    match slot {
        SlotRef::StudioTop => l.studio_top = m,
        SlotRef::StudioMain => l.studio_main = m,
        SlotRef::StudioSide => l.studio_side = m,
        SlotRef::StudioRight => l.studio_right = m,
        SlotRef::Quad(i) => {
            if let Some(q) = l.quad.get_mut(i) {
                *q = m
            }
        }
        SlotRef::Bar(i) => {
            if let Some(b) = l.bar.get_mut(i) {
                b.module = m
            }
        }
        SlotRef::Grid(i) => {
            if let Some(g) = l.grid.get_mut(i) {
                *g = Some(m)
            }
        }
        SlotRef::Single => l.single = m,
    }
}

/// Clamps like `f32::clamp` but never panics when `min > max` (very small windows) or the value
/// is not finite (corrupt persisted layout settings).
fn safe_clamp(v: f32, min: f32, max: f32) -> f32 {
    if !v.is_finite() {
        return min.max(0.0);
    }
    if max < min {
        max.max(0.0)
    } else {
        v.clamp(min, max)
    }
}

/// Geometry of the Studio layout: (top, main, side, right) module rectangles.
fn studio_rects(body: Rect, gap: f32, right_width: f32, top_weight: f32) -> (Rect, Rect, Rect, Rect) {
    let right_w = safe_clamp(right_width, 60.0, body.width() * 0.6);
    let (left, right) = draw::split_right(body, right_w, gap);
    let top_h = safe_clamp(left.height() * top_weight, 40.0, left.height() - 60.0);
    let (top, bottom) = draw::split_top(left, top_h, gap);
    let side_w = safe_clamp(bottom.height() - 40.0, 80.0, bottom.width() * 0.45);
    let (main, side) = draw::split_right(bottom, side_w, gap);
    (top, main, side, right)
}

pub fn draw_layout(viz: &mut Viz, ui: &mut Ui, body: Rect, s: &mut VizSettings, src: &SourceShared, env: &EnvInfo, pal: &Pal) {
    if let Some(m) = viz.st.maximized {
        module_frame(viz, ui, body, m, s, src, env, pal, None);
        return;
    }
    let gap = pal.look.gap.clamp(0.0, 24.0);
    let mut cells: Vec<(SlotRef, Rect)> = Vec::new();
    match s.layout.kind {
        LayoutKind::Studio => {
            let right_w = safe_clamp(s.layout.studio_right_width, 60.0, body.width() * 0.6);
            let (top, main, side, right) = studio_rects(body, gap, s.layout.studio_right_width, s.layout.studio_top_weight);
            let (left, _) = draw::split_right(body, right_w, gap);
            let top_h = top.height();
            cells.push((SlotRef::StudioTop, top));
            cells.push((SlotRef::StudioMain, main));
            cells.push((SlotRef::StudioSide, side));
            cells.push((SlotRef::StudioRight, right));
            let h = Rect::from_min_max(pos2(left.left(), top.bottom()), pos2(left.right(), (top.bottom() + gap).min(left.bottom())));
            let d = splitter(ui, Id::new("split-studio-h"), h.expand2(vec2(0.0, 2.0)), false, pal);
            if d != 0.0 {
                s.layout.studio_top_weight = safe_clamp((top_h + d) / left.height().max(1.0), 0.1, 0.9);
            }
            let v = Rect::from_min_max(pos2(left.right(), body.top()), pos2(right.left(), body.bottom()));
            let d = splitter(ui, Id::new("split-studio-v"), v.expand2(vec2(2.0, 0.0)), true, pal);
            if d != 0.0 {
                s.layout.studio_right_width = safe_clamp(right_w - d, 60.0, body.width() * 0.6);
            }
        }
        LayoutKind::Quad => {
            let mut area = body;
            if s.layout.quad_loudness_overlay {
                let (rest, right) = draw::split_right(body, 150.0f32.min(body.width() * 0.3), gap);
                cells.push((SlotRef::StudioRight, right));
                area = rest;
            }
            let w = (area.width() - gap) / 2.0;
            let h = (area.height() - gap) / 2.0;
            for i in 0..4 {
                let x = area.left() + (i % 2) as f32 * (w + gap);
                let y = area.top() + (i / 2) as f32 * (h + gap);
                cells.push((SlotRef::Quad(i), Rect::from_min_size(pos2(x, y), vec2(w, h))));
            }
        }
        LayoutKind::Horizontal | LayoutKind::Vertical => {
            let horizontal = s.layout.kind == LayoutKind::Horizontal;
            if s.layout.bar.is_empty() {
                s.layout.bar.push(Slot { module: ModuleKind::Spectrum, weight: 1.0 });
            }
            let n = s.layout.bar.len();
            let total: f32 = s.layout.bar.iter().map(|b| b.weight.max(0.05)).sum();
            let len = if horizontal { body.width() } else { body.height() } - gap * (n as f32 - 1.0);
            let mut pos = if horizontal { body.left() } else { body.top() };
            let mut rects = Vec::new();
            for (i, b) in s.layout.bar.iter().enumerate() {
                let sz = len * b.weight.max(0.05) / total;
                let r = if horizontal {
                    Rect::from_min_max(pos2(pos, body.top()), pos2(pos + sz, body.bottom()))
                } else {
                    Rect::from_min_max(pos2(body.left(), pos), pos2(body.right(), pos + sz))
                };
                rects.push(r);
                cells.push((SlotRef::Bar(i), r));
                pos += sz + gap;
            }
            for i in 0..n.saturating_sub(1) {
                let (a, b) = (rects[i], rects[i + 1]);
                let hr = if horizontal {
                    Rect::from_min_max(pos2(a.right(), body.top()), pos2(b.left(), body.bottom())).expand2(vec2(2.0, 0.0))
                } else {
                    Rect::from_min_max(pos2(body.left(), a.bottom()), pos2(body.right(), b.top())).expand2(vec2(0.0, 2.0))
                };
                let d = splitter(ui, Id::new(("split-bar", i)), hr, horizontal, pal);
                if d != 0.0 {
                    let per_px = total / len.max(1.0);
                    let (w0, w1) = (s.layout.bar[i].weight, s.layout.bar[i + 1].weight);
                    let delta = safe_clamp(d * per_px, -(w0 - 0.05), w1 - 0.05);
                    s.layout.bar[i].weight = w0 + delta;
                    s.layout.bar[i + 1].weight = w1 - delta;
                }
            }
        }
        LayoutKind::Grid => {
            let cols = s.layout.grid_cols.clamp(1, 6);
            let rows = s.layout.grid_rows.clamp(1, 6);
            s.layout.grid.resize(cols * rows, None);
            let w = (body.width() - gap * (cols as f32 - 1.0)) / cols as f32;
            let h = (body.height() - gap * (rows as f32 - 1.0)) / rows as f32;
            for i in 0..cols * rows {
                let x = body.left() + (i % cols) as f32 * (w + gap);
                let y = body.top() + (i / cols) as f32 * (h + gap);
                cells.push((SlotRef::Grid(i), Rect::from_min_size(pos2(x, y), vec2(w, h))));
            }
        }
        LayoutKind::Single => cells.push((SlotRef::Single, body)),
    }

    for (slot, rect) in cells {
        match slot_module(s, slot) {
            Some(m) if !s.layout.popped_out.contains(&m) || slot == SlotRef::Single => {
                module_frame(viz, ui, rect, m, s, src, env, pal, Some(slot))
            }
            Some(m) => placeholder(ui, rect, s, pal, slot, &format!("{} is popped out", m.label()), Some(m)),
            None => placeholder(ui, rect, s, pal, slot, "Empty cell", None),
        }
    }
}

fn placeholder(ui: &mut Ui, rect: Rect, s: &mut VizSettings, pal: &Pal, slot: SlotRef, text: &str, popped: Option<ModuleKind>) {
    let p = ui.painter_at(rect);
    p.rect_stroke(rect, pal.rounding, draw::stroke(1.0, pal.border), egui::StrokeKind::Inside);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        format!("{text}\nright-click to choose a module"),
        egui::FontId::proportional(11.0),
        pal.dim,
    );
    let resp = ui.interact(rect, Id::new(("placeholder", format!("{slot:?}"))), Sense::click());
    resp.context_menu(|ui| {
        if let Some(m) = popped {
            if ui.button("Bring back").clicked() {
                s.layout.popped_out.retain(|&x| x != m);
                ui.close_menu();
            }
        }
        for &m in ModuleKind::ALL {
            if ui.button(m.label()).clicked() {
                set_slot(s, slot, m);
                ui.close_menu();
            }
        }
    });
}

fn draw_module(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    (modules::descriptor(mc.module).draw)(ui, rect, resp, mc);
}

fn module_menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    (modules::descriptor(mc.module).menu)(ui, mc);
}

#[allow(clippy::too_many_arguments)]
pub fn module_frame(
    viz: &mut Viz,
    ui: &mut Ui,
    rect: Rect,
    module: ModuleKind,
    s: &mut VizSettings,
    src: &SourceShared,
    env: &EnvInfo,
    pal: &Pal,
    slot: Option<SlotRef>,
) {
    if rect.width() < 20.0 || rect.height() < 20.0 {
        return;
    }
    draw::panel(ui.painter(), rect, pal);
    let id = Id::new(("module", module as u8, slot.map(|s| format!("{s:?}")).unwrap_or_default()));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let mut mc = ModuleCtx { an: &mut viz.analyzer, s, pal, src, env, st: &mut viz.st, module };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(id));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    draw_module(&mut child, rect, &resp, &mut mc);
    let hover = ui.ctx().animate_bool_with_time(id.with("hover"), ui.rect_contains_pointer(rect), 0.18);
    draw::panel_overlay(&ui.painter_at(rect), rect, pal, hover);

    let ctrl = ui.input(|i| i.modifiers.command);
    if resp.clicked() && ctrl {
        mc.st.toggle_freeze(module);
    }
    if resp.double_clicked() && !ctrl {
        mc.st.maximized = if mc.st.maximized == Some(module) { None } else { Some(module) };
    }
    if mc.frozen() {
        draw::badge(ui.painter(), rect.right_top() + vec2(-8.0, 6.0), Align2::RIGHT_TOP, "FROZEN", pal.warn, egui::Color32::BLACK);
    }

    // Hover controls.
    let hovered = ui.rect_contains_pointer(rect);
    if hovered && rect.width() > 150.0 {
        let mut x = rect.right() - 6.0;
        let y = rect.top() + 4.0;
        let frozen_offset = if mc.frozen() { 52.0 } else { 0.0 };
        x -= frozen_offset;
        let mut button = |ui: &mut Ui, label: &str, tip: &str| -> bool {
            let r = Rect::from_min_size(pos2(x - 20.0, y), vec2(20.0, 16.0));
            x -= 22.0;
            let b = ui.put(r, egui::Button::new(egui::RichText::new(label).size(10.0)).small().frame(true));
            b.on_hover_text(tip).clicked()
        };
        if button(ui, "S", "Settings for this module") {
            mc.st.show_settings = true;
            mc.st.settings_tab = super::settings_ui::tab_for(module);
        }
        let max_label = if mc.st.maximized == Some(module) { "-" } else { "+" };
        if button(ui, max_label, "Maximize / restore (double-click)") {
            mc.st.maximized = if mc.st.maximized == Some(module) { None } else { Some(module) };
        }
        if slot.is_some()
            && slot != Some(SlotRef::Single)
            && button(ui, "^", "Pop out into its own window")
            && !mc.s.layout.popped_out.contains(&module)
        {
            mc.s.layout.popped_out.push(module);
        }
        if button(ui, "F", "Freeze (Ctrl+click)") {
            mc.st.toggle_freeze(module);
        }
    }

    resp.context_menu(|ui| {
        ui.set_min_width(190.0);
        module_menu(ui, &mut mc);
        ui.separator();
        let frozen = mc.frozen();
        if ui.button(if frozen { "Unfreeze" } else { "Freeze  (Ctrl+click)" }).clicked() {
            mc.st.toggle_freeze(module);
            ui.close_menu();
        }
        let maxed = mc.st.maximized == Some(module);
        if ui.button(if maxed { "Restore layout" } else { "Maximize  (double-click)" }).clicked() {
            mc.st.maximized = if maxed { None } else { Some(module) };
            ui.close_menu();
        }
        if mc.s.layout.popped_out.contains(&module) {
            if ui.button("Return to layout").clicked() {
                mc.s.layout.popped_out.retain(|&m| m != module);
                ui.close_menu();
            }
        } else if slot.is_some() && slot != Some(SlotRef::Single) && ui.button("Pop out").clicked() {
            mc.s.layout.popped_out.push(module);
            ui.close_menu();
        }
        if let Some(slot) = slot {
            ui.menu_button("Replace with", |ui| {
                for &m in ModuleKind::ALL {
                    if ui.selectable_label(m == module, m.label()).clicked() {
                        set_slot(mc.s, slot, m);
                        ui.close_menu();
                    }
                }
            });
            match slot {
                SlotRef::Bar(i) => {
                    ui.menu_button("Add after this", |ui| {
                        for &m in ModuleKind::ALL {
                            if ui.button(m.label()).clicked() {
                                mc.s.layout.bar.insert(i + 1, Slot { module: m, weight: 1.0 });
                                ui.close_menu();
                            }
                        }
                    });
                    if mc.s.layout.bar.len() > 1 && ui.button("Remove from layout").clicked() {
                        mc.s.layout.bar.remove(i);
                        ui.close_menu();
                    }
                }
                SlotRef::Grid(i) => {
                    let clicked = ui.button("Clear cell").clicked();
                    if clicked {
                        if let Some(g) = mc.s.layout.grid.get_mut(i) {
                            *g = None;
                        }
                        ui.close_menu();
                    }
                }
                _ => {}
            }
        }
        if ui.button("Settings...").clicked() {
            mc.st.show_settings = true;
            mc.st.settings_tab = super::settings_ui::tab_for(module);
            ui.close_menu();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_layout_never_panics_on_small_or_invalid_windows() {
        for (w, h) in [(0.0, 0.0), (10.0, 10.0), (50.0, 40.0), (100.0, 80.0), (300.0, 200.0)] {
            let body = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
            for &(right_width, top_weight) in
                &[(2.0, 0.38), (0.0, 0.0), (1000.0, 1.0), (f32::NAN, f32::NAN), (f32::INFINITY, f32::NEG_INFINITY)]
            {
                let (top, main, side, right) = studio_rects(body, 4.0, right_width, top_weight);
                for r in [top, main, side, right] {
                    assert!(r.min.x.is_finite() && r.min.y.is_finite(), "{r:?}");
                    assert!(r.max.x.is_finite() && r.max.y.is_finite(), "{r:?}");
                    assert!(r.width() >= 0.0 && r.height() >= 0.0, "{r:?}");
                }
            }
        }
    }

    #[test]
    fn safe_clamp_handles_inverted_range() {
        assert_eq!(safe_clamp(500.0, 60.0, 50.0), 50.0);
        assert_eq!(safe_clamp(-10.0, 60.0, -30.0), 0.0);
        assert_eq!(safe_clamp(f32::NAN, 10.0, 20.0), 10.0);
        assert_eq!(safe_clamp(5.0, 0.0, 10.0), 5.0);
    }
}
