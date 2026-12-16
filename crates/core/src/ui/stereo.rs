use super::draw::{self, stroke, with_alpha, Pal};
use super::ModuleCtx;
use crate::analysis::stereo::POLAR_BINS;
use crate::settings::{StereoColor, StereoMode};
use crate::util::gain_to_db;
use egui::{pos2, vec2, Align2, Color32, Mesh, Painter, Pos2, Rect, Response, Shape, Ui};
use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

fn dot(mesh: &mut Mesh, p: Pos2, size: f32, c: Color32) {
    let h = size * 0.5;
    draw::add_rect(mesh, Rect::from_min_max(p - vec2(h, h), p + vec2(h, h)), c);
}

/// Maps (l, r) to screen space for the selected mode. `None` when the point is off-screen.
fn project(mode: StereoMode, l: f32, r: f32, g: f32, center: Pos2, radius: f32) -> Option<(Pos2, bool)> {
    let m = (l + r) * FRAC_1_SQRT_2;
    let sd = (l - r) * FRAC_1_SQRT_2;
    match mode {
        StereoMode::Lissajous => Some((center + vec2(-sd * g, -m * g) * radius, m < 0.0)),
        StereoMode::Scaled => {
            let amp = (m * m + sd * sd).sqrt();
            if amp < 1e-6 {
                return None;
            }
            let k = ((gain_to_db(amp) + 48.0) / 48.0).clamp(0.0, 1.0) / amp;
            Some((center + vec2(-sd * k, -m * k) * radius, m < 0.0))
        }
        StereoMode::Polar | StereoMode::PolarLevel => {
            let amp = (m * m + sd * sd).sqrt() * g;
            let theta = -sd.atan2(m.abs());
            Some((center + vec2(theta.sin(), -theta.cos()) * amp.min(1.05) * radius, m < 0.0))
        }
    }
}

fn guides(p: &Painter, pal: &Pal, mode: StereoMode, center: Pos2, radius: f32) {
    let g = pal.grid;
    let gs = pal.grid_strong;
    match mode {
        StereoMode::Lissajous | StereoMode::Scaled => {
            let d = radius;
            let diamond = vec![
                center + vec2(0.0, -d),
                center + vec2(d, 0.0),
                center + vec2(0.0, d),
                center + vec2(-d, 0.0),
                center + vec2(0.0, -d),
            ];
            p.add(Shape::line(diamond, stroke(1.0, g)));
            p.circle_stroke(center, radius * 0.5, stroke(1.0, g));
            p.line_segment([center + vec2(0.0, -d), center + vec2(0.0, d)], stroke(1.0, gs));
            p.line_segment([center + vec2(-d, 0.0), center + vec2(d, 0.0)], stroke(1.0, g));
            let k = d * FRAC_1_SQRT_2;
            p.line_segment([center + vec2(-k, -k), center + vec2(k, k)], stroke(1.0, g));
            p.line_segment([center + vec2(k, -k), center + vec2(-k, k)], stroke(1.0, g));
            draw::small(p, center + vec2(0.0, -d - 2.0), Align2::CENTER_BOTTOM, "M", pal.dim);
            draw::small(p, center + vec2(-k - 4.0, -k - 4.0), Align2::RIGHT_BOTTOM, "L", pal.dim);
            draw::small(p, center + vec2(k + 4.0, -k - 4.0), Align2::LEFT_BOTTOM, "R", pal.dim);
            draw::small(p, center + vec2(-d - 3.0, 0.0), Align2::RIGHT_CENTER, "+S", pal.dim);
            draw::small(p, center + vec2(d + 3.0, 0.0), Align2::LEFT_CENTER, "-S", pal.dim);
            if mode == StereoMode::Scaled {
                for db in [-12.0f32, -24.0, -36.0] {
                    let rr = (db + 48.0) / 48.0 * radius;
                    p.circle_stroke(center, rr, stroke(1.0, with_alpha(g, 0.6)));
                    draw::small(p, center + vec2(2.0, -rr), Align2::LEFT_BOTTOM, format!("{db:.0}"), with_alpha(pal.dim, 0.7));
                }
            }
        }
        StereoMode::Polar | StereoMode::PolarLevel => {
            for k in 1..=4 {
                let rr = radius * k as f32 / 4.0;
                let pts: Vec<Pos2> = (0..=48)
                    .map(|i| {
                        let a = -FRAC_PI_2 + PI * i as f32 / 48.0;
                        center + vec2(a.sin(), -a.cos()) * rr
                    })
                    .collect();
                p.add(Shape::line(pts, stroke(1.0, if k == 4 { gs } else { g })));
            }
            for (deg, label) in [(-90.0f32, "+S"), (-45.0, "L"), (0.0, "M"), (45.0, "R"), (90.0, "-S")] {
                let a = deg.to_radians();
                let dir = vec2(a.sin(), -a.cos());
                p.line_segment([center, center + dir * radius], stroke(1.0, if deg == 0.0 { gs } else { g }));
                draw::small(p, center + dir * (radius + 8.0), Align2::CENTER_CENTER, label, pal.dim);
            }
            if mode == StereoMode::PolarLevel {
                for (k, db) in [(1, -45), (2, -30), (3, -15)] {
                    let rr = radius * k as f32 / 4.0;
                    draw::small(p, center + vec2(3.0, -rr), Align2::LEFT_BOTTOM, format!("{db}"), with_alpha(pal.dim, 0.7));
                }
            }
        }
    }
}

fn hbar(p: &Painter, pal: &Pal, r: Rect, label: &str, v: f32, left: &str, right: &str, color: Color32, centered: bool) {
    let label_w = 64.0;
    let (lr, bar) = draw::split_left(r, label_w, 4.0);
    draw::small(p, pos2(lr.left(), lr.center().y), Align2::LEFT_CENTER, label, pal.dim);
    p.rect_filled(bar, 2.0, pal.well(0.35));
    let c = bar.center().x;
    let x = c + v.clamp(-1.0, 1.0) * bar.width() / 2.0;
    if centered {
        p.rect_filled(Rect::from_min_max(pos2(c.min(x), bar.top() + 2.0), pos2(c.max(x), bar.bottom() - 2.0)), 1.0, color);
    } else {
        p.line_segment([pos2(x, bar.top()), pos2(x, bar.bottom())], stroke(2.5, color));
    }
    p.line_segment([pos2(c, bar.top()), pos2(c, bar.bottom())], stroke(1.0, pal.grid_strong));
    draw::small(p, pos2(bar.left() + 2.0, bar.center().y), Align2::LEFT_CENTER, left, with_alpha(pal.dim, 0.8));
    draw::small(p, pos2(bar.right() - 2.0, bar.center().y), Align2::RIGHT_CENTER, right, with_alpha(pal.dim, 0.8));
}

fn corr_color(pal: &Pal, c: f32) -> Color32 {
    if c < 0.0 {
        pal.bad
    } else if c < 0.3 {
        pal.warn
    } else {
        pal.good
    }
}

pub fn draw(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.stereo;
    let an = &mc.an.stereo;
    let p = ui.painter_at(rect);
    draw::title(&p, rect, pal, &format!("STEREO  ·  {}", s.mode.label()));

    let mut body = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 6.0));
    let row = 14.0;
    let mut rows: Vec<Rect> = Vec::new();
    let take = |body: &mut Rect, h: f32, rows: &mut Vec<Rect>| {
        if body.height() > h + 60.0 {
            let (rest, r) = draw::split_bottom(*body, h, 3.0);
            *body = rest;
            rows.push(r);
            true
        } else {
            false
        }
    };
    let hist_rect = if s.correlation_history && take(&mut body, 30.0, &mut rows) { rows.pop() } else { None };
    let band_rects: Vec<Rect> = if s.band_correlation {
        let mut v = Vec::new();
        for _ in 0..3 {
            if take(&mut body, 10.0, &mut rows) {
                v.push(rows.pop().unwrap());
            }
        }
        v.reverse();
        v
    } else {
        Vec::new()
    };
    let bal_rect = if s.show_balance && take(&mut body, row, &mut rows) { rows.pop() } else { None };
    let corr_rect = if s.show_correlation && take(&mut body, row, &mut rows) { rows.pop() } else { None };

    // Scope area.
    let polar = matches!(s.mode, StereoMode::Polar | StereoMode::PolarLevel);
    let (center, radius) = if polar {
        let r = (body.width() / 2.0 - 16.0).min(body.height() - 18.0).max(10.0);
        (pos2(body.center().x, body.center().y + r / 2.0 + 2.0), r)
    } else {
        let r = (body.width().min(body.height()) / 2.0 - 12.0).max(10.0);
        (body.center(), r)
    };
    guides(&p, pal, s.mode, center, radius);
    let g = an.gain;

    if s.mode == StereoMode::PolarLevel {
        let pt = |i: usize, db: f32| {
            let theta = (i as f32 / (POLAR_BINS - 1) as f32 - 0.5) * PI;
            let k = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
            center + vec2(theta.sin(), -theta.cos()) * k * radius
        };
        let mut mesh = Mesh::default();
        mesh.colored_vertex(center, with_alpha(pal.primary, 0.15));
        for i in 0..POLAR_BINS {
            mesh.colored_vertex(pt(i, an.polar[i]), with_alpha(pal.primary, 0.6));
            if i > 0 {
                mesh.add_triangle(0, i as u32, i as u32 + 1);
            }
        }
        p.add(mesh);
        let line: Vec<Pos2> = (0..POLAR_BINS).map(|i| pt(i, an.polar[i])).collect();
        draw::trace(&p, pal, line, pal.line, pal.primary);
        let peak: Vec<Pos2> = (0..POLAR_BINS).map(|i| pt(i, an.polar_peak[i])).collect();
        p.add(Shape::line(peak, stroke(1.0, with_alpha(pal.text, 0.45))));
    } else {
        let size = s.point_size.max(0.5);
        let mut mesh = Mesh::default();
        let n = an.points.len().max(1) as f32;
        let base_alpha = (0.35 + 1200.0 / n).clamp(0.25, 0.9);
        match s.color {
            StereoColor::MultiBand if an.band_points.iter().any(|b| !b.is_empty()) => {
                for (b, color) in [(0usize, pal.low), (1, pal.mid), (2, pal.high)] {
                    for pt in &an.band_points[b] {
                        if let Some((q, _)) = project(s.mode, pt[0], pt[1], g, center, radius) {
                            dot(&mut mesh, q, size, with_alpha(color, base_alpha));
                        }
                    }
                }
            }
            _ => {
                let rgb = s.color == StereoColor::Rgb && an.point_bands.len() == an.points.len();
                for (i, pt) in an.points.iter().enumerate() {
                    if let Some((q, inverted)) = project(s.mode, pt[0], pt[1], g, center, radius) {
                        let c = if rgb {
                            let b = an.point_bands[i];
                            draw::band_color(pal, b[0], b[1] * 1.6, b[2] * 2.6)
                        } else if polar && inverted {
                            pal.bad
                        } else {
                            pal.primary
                        };
                        dot(&mut mesh, q, size, with_alpha(c, base_alpha));
                    }
                }
            }
        }
        p.add(mesh);
    }
    if g > 1.05 && s.auto_gain && s.mode != StereoMode::Scaled {
        draw::small(&p, pos2(body.right(), body.top()), Align2::RIGHT_TOP, format!("+{:.0} dB", gain_to_db(g)), pal.dim);
    }

    if let Some(r) = corr_rect {
        hbar(&p, pal, r, &format!("corr {:+.2}", an.correlation), an.correlation, "-1", "+1", corr_color(pal, an.correlation), true);
    }
    if let Some(r) = bal_rect {
        let bal_db = if an.balance.abs() < 0.999 { gain_to_db((1.0 + an.balance) / (1.0 - an.balance)) } else { 0.0 };
        hbar(&p, pal, r, &format!("bal {:+.1}", bal_db), an.balance, "L", "R", pal.secondary, false);
    }
    for (b, r) in band_rects.iter().enumerate() {
        let name = ["low", "mid", "high"][b];
        let v = an.band_correlation[b];
        hbar(&p, pal, *r, &format!("{name} {v:+.2}"), v, "", "", corr_color(pal, v), true);
    }
    if let Some(r) = hist_rect {
        p.rect_filled(r, 2.0, pal.well(0.35));
        let mid = r.center().y;
        p.line_segment([pos2(r.left(), mid), pos2(r.right(), mid)], stroke(1.0, pal.grid));
        let n = an.correlation_history.len();
        if n > 1 {
            let cap = 900.0;
            let pts: Vec<Pos2> = an
                .correlation_history
                .iter()
                .enumerate()
                .map(|(i, &c)| pos2(r.right() - (n - 1 - i) as f32 / cap * r.width(), mid - c.clamp(-1.0, 1.0) * r.height() * 0.48))
                .collect();
            let neg: Vec<Pos2> = pts.clone();
            p.add(Shape::line(neg, stroke(1.0, pal.good)));
            let mut mesh = Mesh::default();
            for (i, &c) in an.correlation_history.iter().enumerate() {
                if c < 0.0 {
                    let x = r.right() - (n - 1 - i) as f32 / cap * r.width();
                    draw::add_rect(&mut mesh, Rect::from_min_max(pos2(x - 0.5, mid), pos2(x + 0.5, mid - c * r.height() * 0.48)), with_alpha(pal.bad, 0.7));
                }
            }
            p.add(mesh);
        }
        draw::small(&p, pos2(r.left() + 3.0, r.top() + 1.0), Align2::LEFT_TOP, "correlation, 30 s", pal.dim);
    }
    draw::small(
        &p,
        pos2(body.left(), body.top()),
        Align2::LEFT_TOP,
        format!("width {:.0}%", an.width * 100.0),
        pal.dim,
    );

    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if body.contains(pos) {
                let text = format!(
                    "correlation {:+.2}\nbalance {:+.2}\nwidth (side energy) {:.0}%\nlow {:+.2}  mid {:+.2}  high {:+.2}",
                    an.correlation,
                    an.balance,
                    an.width * 100.0,
                    an.band_correlation[0],
                    an.band_correlation[1],
                    an.band_correlation[2]
                );
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
}

pub fn menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.stereo;
    ui.menu_button("Mode", |ui| {
        for &m in StereoMode::ALL {
            ui.radio_value(&mut s.mode, m, m.label());
        }
    });
    ui.menu_button("Coloring", |ui| {
        for &c in StereoColor::ALL {
            ui.radio_value(&mut s.color, c, c.label());
        }
    });
    ui.menu_button("Window", |ui| {
        for ms in [10.0f32, 20.0, 40.0, 80.0, 150.0, 300.0] {
            ui.radio_value(&mut s.window_ms, ms, format!("{ms} ms"));
        }
    });
    ui.add(egui::Slider::new(&mut s.point_size, 0.5..=5.0).text("Dot size"));
    ui.checkbox(&mut s.auto_gain, "Auto gain");
    ui.checkbox(&mut s.show_correlation, "Correlation meter");
    ui.checkbox(&mut s.show_balance, "Balance meter");
    ui.checkbox(&mut s.band_correlation, "Per-band correlation");
    ui.checkbox(&mut s.correlation_history, "Correlation history");
}
