use super::draw::{self, stroke, with_alpha};
use super::{editors, ModuleCtx};
use crate::analysis::spectrogram::SG_COLS;
use crate::settings::{FreqScale, Orientation, SpecChannel};
use crate::util::{fmt_freq_precise, note_name, FreqAxis};
use egui::{pos2, vec2, Align2, Color32, Mesh, Rect, Response, Ui};

/// Draws the scrolling texture so the newest column sits at the right (horizontal) or top
/// (vertical) edge.
fn draw_texture(p: &egui::Painter, tex: egui::TextureId, plot: Rect, write: usize, orientation: Orientation) {
    let n = SG_COLS as f32;
    let w = write as f32 / n;
    let mut mesh = Mesh::with_texture(tex);
    let white = Color32::WHITE;
    match orientation {
        Orientation::Horizontal => {
            // Older part: columns write..N on the left, newer part: 0..write on the right.
            let split = plot.left() + (1.0 - w) * plot.width();
            let a = Rect::from_min_max(plot.min, pos2(split, plot.bottom()));
            let b = Rect::from_min_max(pos2(split, plot.top()), plot.max);
            if a.width() > 0.0 {
                mesh.add_rect_with_uv(a, Rect::from_min_max(pos2(w, 0.0), pos2(1.0, 1.0)), white);
            }
            if b.width() > 0.0 {
                mesh.add_rect_with_uv(b, Rect::from_min_max(pos2(0.0, 0.0), pos2(w, 1.0)), white);
            }
        }
        Orientation::Vertical => {
            // Newest at the top, so v runs backwards.
            let split = plot.top() + w * plot.height();
            let a = Rect::from_min_max(plot.min, pos2(plot.right(), split));
            let b = Rect::from_min_max(pos2(plot.left(), split), plot.max);
            let flip_v = |r: Rect, v_top: f32, v_bottom: f32, mesh: &mut Mesh| {
                let i = mesh.vertices.len() as u32;
                let vtx = |pos, uv| egui::epaint::Vertex { pos, uv, color: white };
                mesh.vertices.push(vtx(r.left_top(), pos2(0.0, v_top)));
                mesh.vertices.push(vtx(r.right_top(), pos2(1.0, v_top)));
                mesh.vertices.push(vtx(r.right_bottom(), pos2(1.0, v_bottom)));
                mesh.vertices.push(vtx(r.left_bottom(), pos2(0.0, v_bottom)));
                mesh.add_triangle(i, i + 1, i + 2);
                mesh.add_triangle(i, i + 2, i + 3);
            };
            if a.height() > 0.0 {
                flip_v(a, w, 0.0, &mut mesh);
            }
            if b.height() > 0.0 {
                flip_v(b, 1.0, w, &mut mesh);
            }
        }
    }
    p.add(mesh);
}

pub fn draw(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.spectrogram;
    let an = &mc.an.spectrogram;
    let p = ui.painter_at(rect);
    let span = an.hop_s * SG_COLS as f32;
    draw::title(
        &p,
        rect,
        pal,
        &format!(
            "SPECTROGRAM  ·  {}  ·  FFT {}{}  ·  {:.1} s",
            s.channel.label(),
            s.fft_size,
            if s.multi_resolution { " MR" } else { "" },
            span
        ),
    );
    let horizontal = s.orientation == Orientation::Horizontal;
    let plot = if horizontal {
        Rect::from_min_max(rect.min + vec2(8.0, 22.0), rect.max - vec2(8.0, 16.0))
    } else {
        Rect::from_min_max(rect.min + vec2(30.0, 22.0), rect.max - vec2(8.0, 16.0))
    };
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    p.rect_filled(plot, 0.0, s.color_map.eval(0.0));
    if let Some(tex) = &an.texture {
        draw_texture(&p, tex.id(), plot, an.write, s.orientation);
    }

    let axis = FreqAxis::new(s.freq_scale, s.min_freq, s.max_freq);
    let two = s.channel == SpecChannel::MidSide;
    // Sub-plots per signal (MidSide puts mid in the low half / left half).
    let halves: Vec<(Rect, &str)> = if two {
        if horizontal {
            let h = plot.height() / 2.0;
            vec![
                (Rect::from_min_max(pos2(plot.left(), plot.top() + h), plot.max), "Mid"),
                (Rect::from_min_max(plot.min, pos2(plot.right(), plot.top() + h)), "Side"),
            ]
        } else {
            let w = plot.width() / 2.0;
            vec![
                (Rect::from_min_max(plot.min, pos2(plot.left() + w, plot.bottom())), "Mid"),
                (Rect::from_min_max(pos2(plot.left() + w, plot.top()), plot.max), "Side"),
            ]
        }
    } else {
        vec![(plot, "")]
    };
    if s.show_grid {
        for (r, label) in &halves {
            if horizontal {
                draw::freq_grid_y(&p, pal, *r, &axis, true);
            } else {
                draw::freq_grid_x(&p, pal, *r, &axis, true);
            }
            if !label.is_empty() {
                draw::badge(&p, r.right_top() + vec2(-4.0, 4.0), Align2::RIGHT_TOP, label, with_alpha(pal.panel, 0.8), pal.text);
            }
        }
        if two {
            let (a, b) = (halves[0].0, halves[1].0);
            let line = if horizontal {
                [pos2(plot.left(), a.top()), pos2(plot.right(), a.top())]
            } else {
                [pos2(a.right(), plot.top()), pos2(a.right(), b.bottom())]
            };
            p.line_segment(line, stroke(1.5, pal.border));
        }
        // Time ticks (seconds ago).
        let step = crate::util::nice_step(span / 6.0).max(0.05);
        let mut t = 0.0;
        while t <= span + 1e-3 {
            let frac = t / span.max(1e-3);
            if horizontal {
                let x = plot.right() - frac * plot.width();
                p.line_segment([pos2(x, plot.bottom()), pos2(x, plot.bottom() + 3.0)], stroke(1.0, pal.dim));
                draw::small(&p, pos2(x, plot.bottom() + 3.0), Align2::CENTER_TOP, format!("-{t:.1}s"), pal.dim);
            } else {
                let y = plot.top() + frac * plot.height();
                draw::small(&p, pos2(plot.left() - 3.0, y), Align2::RIGHT_CENTER, format!("-{t:.1}"), pal.dim);
            }
            t += step;
        }
    }

    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if plot.contains(pos) {
                let (time_frac, (sub, which)) = if horizontal {
                    let idx = halves.iter().position(|(r, _)| r.contains(pos)).unwrap_or(0);
                    ((plot.right() - pos.x) / plot.width(), (halves[idx].0, idx))
                } else {
                    let idx = halves.iter().position(|(r, _)| r.contains(pos)).unwrap_or(0);
                    ((pos.y - plot.top()) / plot.height(), (halves[idx].0, idx))
                };
                let ft = if horizontal {
                    (sub.bottom() - pos.y) / sub.height()
                } else {
                    (pos.x - sub.left()) / sub.width()
                };
                let f = axis.from_t(ft.clamp(0.0, 1.0));
                let cols_ago = (time_frac * SG_COLS as f32) as usize;
                let mut text = format!("{}  {}\n-{:.2} s", fmt_freq_precise(f), note_name(f, 440.0), time_frac * span);
                if let Some(v) = an.value_at(cols_ago, f, which) {
                    text += &format!("\n{:.1} dB", v);
                }
                if horizontal {
                    p.line_segment([pos2(plot.left(), pos.y), pos2(plot.right(), pos.y)], stroke(1.0, with_alpha(Color32::WHITE, 0.3)));
                } else {
                    p.line_segment([pos2(pos.x, plot.top()), pos2(pos.x, plot.bottom())], stroke(1.0, with_alpha(Color32::WHITE, 0.3)));
                }
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
    // Scale legend.
    let lr = Rect::from_min_size(pos2(rect.right() - 92.0, rect.top() + 6.0), vec2(56.0, 6.0));
    if rect.width() > 260.0 {
        let mut mesh = Mesh::default();
        for i in 0..28 {
            let t = i as f32 / 27.0;
            let x0 = lr.left() + t * lr.width();
            draw::add_rect(&mut mesh, Rect::from_min_max(pos2(x0, lr.top()), pos2(x0 + lr.width() / 27.0 + 0.5, lr.bottom())), s.color_map.eval(t));
        }
        p.add(mesh);
        draw::small(&p, pos2(lr.left() - 3.0, lr.center().y), Align2::RIGHT_CENTER, format!("{:.0}", s.min_db), pal.dim);
        draw::small(&p, pos2(lr.right() + 3.0, lr.center().y), Align2::LEFT_CENTER, format!("{:.0}", s.max_db), pal.dim);
    }
}

pub fn menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.spectrogram;
    ui.menu_button("Channel", |ui| {
        for &c in SpecChannel::ALL {
            ui.radio_value(&mut s.channel, c, c.label());
        }
    });
    ui.menu_button("Orientation", |ui| {
        for &o in Orientation::ALL {
            ui.radio_value(&mut s.orientation, o, o.label());
        }
    });
    ui.menu_button("Resolution", |ui| {
        for size in [1024usize, 2048, 4096, 8192, 16384] {
            ui.radio_value(&mut s.fft_size, size, format!("FFT {size}"));
        }
        ui.checkbox(&mut s.multi_resolution, "Multi-resolution");
    });
    ui.menu_button("Time span", |ui| {
        for v in [1.0f32, 2.0, 4.0, 8.0, 16.0, 30.0, 60.0] {
            ui.radio_value(&mut s.time_span_s, v, format!("{v:.0} s"));
        }
    });
    ui.menu_button("Frequency scale", |ui| {
        for &f in FreqScale::ALL {
            ui.radio_value(&mut s.freq_scale, f, f.label());
        }
    });
    ui.menu_button("Range", |ui| {
        for (lo, hi) in [(-120.0f32, 0.0f32), (-100.0, -10.0), (-90.0, -20.0), (-80.0, -30.0)] {
            if ui.radio(s.min_db == lo && s.max_db == hi, format!("{lo:.0} .. {hi:.0} dB")).clicked() {
                s.min_db = lo;
                s.max_db = hi;
            }
        }
    });
    ui.menu_button("Color map", |ui| {
        editors::color_map_choices(ui, &mut s.color_map, mc.st);
    });
    ui.checkbox(&mut s.show_grid, "Grid and labels");
    if ui.button("Clear").clicked() {
        mc.an.spectrogram.clear();
        ui.close_menu();
    }
}
