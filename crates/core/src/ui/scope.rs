use super::draw::{self, stroke, with_alpha};
use super::ModuleCtx;
use crate::analysis::scope::{TraceKind, SCOPE_POINTS};
use crate::settings::{ScopeChannels, Trigger};
use crate::util::{fmt_freq_precise, gain_to_db, note_name};
use egui::{pos2, vec2, Align2, Mesh, Pos2, Rect, Response, Shape, Ui};

pub fn draw(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.scope;
    let an = &mc.an.scope;
    let p = ui.painter_at(rect);
    let window_ms = an.window_s * 1000.0;
    let trig = if an.beat_mode {
        format!("{} beat{}", s.beats, if s.beats == 1.0 { "" } else { "s" })
    } else if s.trigger == Trigger::Pitch {
        format!("{} cycles", s.cycles)
    } else {
        s.trigger.label().to_owned()
    };
    draw::title(&p, rect, pal, &format!("OSCILLOSCOPE  ·  {}  ·  {}  ·  {:.1} ms", s.channels.label(), trig, window_ms));
    let plot = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 16.0));
    if plot.width() < 20.0 || plot.height() < 16.0 {
        return;
    }
    let mid = plot.center().y;
    let half = plot.height() / 2.0 * 0.95;
    let g = an.gain;
    let to_y = |v: f32| (mid - v * g * half).clamp(plot.top(), plot.bottom());
    let to_x = |i: usize| plot.left() + i as f32 / (SCOPE_POINTS - 1) as f32 * plot.width();

    // Grid.
    p.line_segment([pos2(plot.left(), mid), pos2(plot.right(), mid)], stroke(1.0, pal.grid_strong));
    for lv in [0.5f32, 1.0] {
        let y = lv / g.max(1e-6);
        if y <= 1.05 {
            for yy in [to_y(y), to_y(-y)] {
                p.line_segment([pos2(plot.left(), yy), pos2(plot.right(), yy)], stroke(1.0, pal.grid));
            }
            draw::small(&p, pos2(plot.left() + 2.0, to_y(y)), Align2::LEFT_BOTTOM, format!("{:.0} dB", gain_to_db(y)), pal.dim);
        }
    }
    if an.beat_mode {
        let beats = s.beats.max(0.0625);
        let subdiv = if beats <= 1.0 {
            4.0
        } else if beats <= 4.0 {
            1.0
        } else {
            0.25
        };
        let n = (beats * subdiv).round().max(1.0) as usize;
        for k in 0..=n {
            let x = plot.left() + k as f32 / n as f32 * plot.width();
            let strong = (k as f32 / subdiv).fract() < 1e-3;
            p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.0, if strong { pal.grid_strong } else { pal.grid }));
        }
    } else if s.ms_grid && window_ms > 0.0 {
        let step = crate::util::nice_step(window_ms / 8.0).max(0.01);
        let mut t = 0.0;
        while t <= window_ms + 1e-3 {
            let x = plot.left() + t / window_ms * plot.width();
            p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.0, pal.grid));
            let label = if step < 1.0 { format!("{t:.2}") } else { format!("{t:.0}") };
            draw::small(&p, pos2(x, plot.bottom() + 2.0), Align2::CENTER_TOP, format!("{label} ms"), pal.dim);
            t += step;
        }
    }

    // Persistence (older frames of the first trace).
    let n_pers = an.persistence.len();
    for (k, pts) in an.persistence.iter().enumerate().rev() {
        let a = 0.28 * (1.0 - (k as f32 + 1.0) / (n_pers as f32 + 1.0));
        let line: Vec<Pos2> = pts.iter().enumerate().map(|(i, v)| pos2(to_x(i), to_y(0.5 * (v[0] + v[1])))).collect();
        p.add(Shape::line(line, stroke(pal.line, with_alpha(pal.primary, a))));
    }

    for t in an.traces.iter().rev() {
        let color = match t.kind {
            TraceKind::Main(sig) => pal.signal_color(sig),
            TraceKind::Sidechain => pal.tertiary,
            TraceKind::Peer(_) => t.color.unwrap_or(pal.secondary),
        };
        let main = matches!(t.kind, TraceKind::Main(_));
        let alpha = if main { 1.0 } else { 0.8 };
        if an.envelope {
            let mut mesh = Mesh::default();
            for (i, v) in t.points.iter().enumerate() {
                let x = to_x(i);
                mesh.colored_vertex(pos2(x, to_y(v[1])), with_alpha(color, 0.75 * alpha));
                mesh.colored_vertex(pos2(x, to_y(v[0]).max(to_y(v[1]) + 1.0)), with_alpha(color, 0.75 * alpha));
                if i > 0 {
                    let b = i as u32 * 2;
                    mesh.add_triangle(b - 2, b - 1, b);
                    mesh.add_triangle(b - 1, b + 1, b);
                }
            }
            p.add(mesh);
        } else {
            let line: Vec<Pos2> = t.points.iter().enumerate().map(|(i, v)| pos2(to_x(i), to_y(v[0]))).collect();
            if s.fill && main {
                p.add(draw::fill_under(&line, mid, with_alpha(color, 0.25), with_alpha(color, 0.05)));
            }
            draw::trace(&p, pal, line, pal.line, with_alpha(color, alpha));
        }
    }

    if let Some(ph) = an.playhead {
        let x = plot.left() + ph * plot.width();
        p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.5, with_alpha(pal.text, 0.7)));
    }

    // Legends and status.
    let mut ly = plot.top() + 2.0;
    if an.traces.len() > 1 {
        for t in &an.traces {
            let color = match t.kind {
                TraceKind::Main(sig) => pal.signal_color(sig),
                TraceKind::Sidechain => pal.tertiary,
                TraceKind::Peer(_) => t.color.unwrap_or(pal.secondary),
            };
            draw::small(&p, pos2(plot.right() - 4.0, ly), Align2::RIGHT_TOP, &t.label, color);
            ly += 12.0;
        }
    }
    if s.show_pitch {
        let text = match mc.an.pitch.freq {
            Some(f) => format!("{}  {}", note_name(f, mc.s.tuner.a4_hz), fmt_freq_precise(f)),
            None => "no pitch".to_owned(),
        };
        draw::mono(&p, pos2(plot.left() + 4.0, plot.top() + 2.0), Align2::LEFT_TOP, text, 11.0, pal.text);
    }
    if s.trigger != Trigger::Free && !an.triggered && !an.beat_mode {
        draw::small(&p, pos2(plot.left() + 4.0, plot.bottom() - 2.0), Align2::LEFT_BOTTOM, "not triggered", pal.warn);
    }
    if s.trigger == Trigger::Beat && !an.beat_mode {
        draw::small(&p, pos2(plot.left() + 4.0, plot.bottom() - 14.0), Align2::LEFT_BOTTOM, "no host tempo, using 120 BPM", pal.dim);
    }

    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if plot.contains(pos) {
                let frac = (pos.x - plot.left()) / plot.width();
                let i = (frac * (SCOPE_POINTS - 1) as f32).round() as usize;
                p.line_segment([pos2(pos.x, plot.top()), pos2(pos.x, plot.bottom())], stroke(1.0, with_alpha(pal.text, 0.25)));
                let mut text = format!("{:.2} ms", frac * window_ms);
                for t in &an.traces {
                    if let Some(v) = t.points.get(i) {
                        text += &format!("\n{:<9} {:+.3}", t.label, 0.5 * (v[0] + v[1]));
                    }
                }
                let cursor = (mid - pos.y) / half / g.max(1e-6);
                text += &format!("\ncursor {:+.3} ({:.1} dB)", cursor, gain_to_db(cursor.abs()));
                text += "\nscroll to zoom";
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }

    // Scroll to zoom the time window.
    if resp.hovered() {
        let dy = ui.input(|i| i.raw_scroll_delta.y);
        if dy != 0.0 {
            let s = &mut mc.s.scope;
            let up = dy > 0.0;
            match s.trigger {
                Trigger::Pitch => s.cycles = if up { s.cycles.saturating_sub(1).max(1) } else { (s.cycles + 1).min(64) },
                Trigger::Beat => s.beats = if up { (s.beats / 2.0).max(0.0625) } else { (s.beats * 2.0).min(16.0) },
                _ => s.window_ms = (s.window_ms * if up { 0.85 } else { 1.0 / 0.85 }).clamp(0.5, 2000.0),
            }
        }
    }
}

pub fn menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.scope;
    ui.menu_button("Channels", |ui| {
        for &c in ScopeChannels::ALL {
            ui.radio_value(&mut s.channels, c, c.label());
        }
    });
    ui.menu_button("Trigger", |ui| {
        for &t in Trigger::ALL {
            ui.radio_value(&mut s.trigger, t, t.label());
        }
    });
    match s.trigger {
        Trigger::Pitch => {
            ui.menu_button("Cycles", |ui| {
                for c in [1u32, 2, 3, 4, 6, 8, 16] {
                    ui.radio_value(&mut s.cycles, c, format!("{c}"));
                }
            });
        }
        Trigger::Beat => {
            ui.menu_button("Length", |ui| {
                for (b, l) in [
                    (0.25f32, "1/16 note"),
                    (0.5, "1/8 note"),
                    (1.0, "1 beat"),
                    (2.0, "2 beats"),
                    (4.0, "1 bar (4/4)"),
                    (8.0, "2 bars"),
                    (16.0, "4 bars"),
                ] {
                    ui.radio_value(&mut s.beats, b, l);
                }
            });
        }
        _ => {
            ui.menu_button("Window", |ui| {
                for ms in [2.0f32, 5.0, 10.0, 25.0, 50.0, 100.0, 250.0, 500.0, 1000.0] {
                    ui.radio_value(&mut s.window_ms, ms, format!("{ms} ms"));
                }
            });
        }
    }
    ui.menu_button("Gain", |ui| {
        ui.checkbox(&mut s.auto_gain, "Auto gain");
        ui.add_enabled(!s.auto_gain, egui::Slider::new(&mut s.gain_db, -12.0..=48.0).text("dB"));
    });
    ui.menu_button("Persistence", |ui| {
        for n in [0u32, 2, 4, 8, 16] {
            ui.radio_value(&mut s.persistence, n, if n == 0 { "Off".to_owned() } else { format!("{n} frames") });
        }
    });
    ui.checkbox(&mut s.fill, "Fill");
    ui.checkbox(&mut s.show_pitch, "Show pitch");
    ui.checkbox(&mut s.ms_grid, "Time grid");
    ui.checkbox(&mut s.sidechain_layer, "Sidechain layer");
    ui.checkbox(&mut s.instance_layers, "Other instances");
    if s.sidechain_layer || s.instance_layers {
        ui.add(egui::Slider::new(&mut s.layer_offset_ms, -50.0..=50.0).text("Layer offset ms"));
    }
}
