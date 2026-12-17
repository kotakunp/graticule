use crate::settings::{VuChannel, VuKind};
use crate::theme::{FontChoice, VuFace};
use crate::ui::draw::{self, stroke, Pal};
use crate::ui::ModuleCtx;
use crate::util::fmt_db;
use egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Response, Shape, Ui};

struct VuScale {
    min: f32,
    max: f32,
    ticks: Vec<(f32, String)>,
    red_from: f32,
    /// Reading offset relative to the calibration level.
    reference: f32,
    unit: &'static str,
    linear_voltage: bool,
}

fn vu_scale(kind: VuKind) -> VuScale {
    let t = |v: &[f32]| v.iter().map(|&x| (x, if x > 0.0 { format!("+{x:.0}") } else { format!("{x:.0}") })).collect::<Vec<_>>();
    match kind {
        VuKind::Vu => VuScale {
            min: -20.0,
            max: 3.0,
            ticks: t(&[-20.0, -10.0, -7.0, -5.0, -3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0]),
            red_from: 0.0,
            reference: 0.0,
            unit: "VU",
            linear_voltage: true,
        },
        VuKind::PpmBbc => VuScale {
            min: -14.0,
            max: 12.0,
            ticks: vec![
                (-14.0, "1".into()),
                (-8.0, "2".into()),
                (-4.0, "3".into()),
                (0.0, "4".into()),
                (4.0, "5".into()),
                (8.0, "6".into()),
                (12.0, "7".into()),
            ],
            red_from: 8.0,
            reference: 0.0,
            unit: "dB rel. 4",
            linear_voltage: false,
        },
        VuKind::PpmEbu => VuScale {
            min: -12.0,
            max: 12.0,
            ticks: (-6..=6)
                .map(|i| {
                    let v = i as f32 * 2.0;
                    (v, if i == 0 { "TEST".to_owned() } else { format!("{:+.0}", v) })
                })
                .collect(),
            red_from: 9.0,
            reference: 0.0,
            unit: "dB rel. TEST",
            linear_voltage: false,
        },
        VuKind::PpmDin => VuScale {
            min: -50.0,
            max: 5.0,
            ticks: t(&[-50.0, -40.0, -30.0, -20.0, -10.0, -5.0, 0.0, 5.0]),
            red_from: 0.0,
            reference: 9.0,
            unit: "dB",
            linear_voltage: false,
        },
        VuKind::PpmNordic => VuScale {
            min: -36.0,
            max: 12.0,
            ticks: (-6..=2)
                .map(|i| {
                    let v = i as f32 * 6.0;
                    (v, if i == 0 { "TEST".to_owned() } else { format!("{:+.0}", v) })
                })
                .collect(),
            red_from: 9.0,
            reference: 0.0,
            unit: "dB rel. TEST",
            linear_voltage: false,
        },
    }
}

fn vu_t(sc: &VuScale, v: f32) -> f32 {
    let v = v.clamp(sc.min - 2.0, sc.max + 0.5);
    if sc.linear_voltage {
        let g = |d: f32| 10f32.powf(d / 20.0);
        ((g(v) - g(sc.min)) / (g(sc.max) - g(sc.min))).clamp(-0.03, 1.02)
    } else {
        ((v - sc.min) / (sc.max - sc.min)).clamp(-0.03, 1.02)
    }
}

#[allow(clippy::too_many_arguments)]
fn vu_face(p: &Painter, pal: &Pal, r: Rect, sc: &VuScale, value: f32, label: &str, led: bool, clip: bool, classic: bool) {
    let k = pal.brightness;
    let cream = draw::scale_color(Color32::from_rgb(236, 222, 176), k);
    let kind = match pal.look.vu_face {
        VuFace::Auto if classic => VuFace::Cream,
        VuFace::Auto => VuFace::Dark,
        f => f,
    };
    let (face, ink, red, needle) = match kind {
        VuFace::Phosphor => (draw::shade(pal.panel, -0.2), pal.primary, pal.warn, draw::shade(pal.primary, 0.45)),
        VuFace::Neon => (draw::shade(pal.panel, -0.25), pal.dim, pal.bad, pal.primary),
        VuFace::Cream => (
            cream,
            draw::scale_color(Color32::from_rgb(34, 28, 20), k),
            draw::scale_color(Color32::from_rgb(196, 44, 30), k),
            draw::scale_color(Color32::from_rgb(24, 20, 16), k),
        ),
        VuFace::Paper => (pal.panel, pal.text, pal.secondary, pal.secondary),
        VuFace::Dark | VuFace::Auto => (
            draw::scale_color(Color32::from_rgb(14, 15, 18), k),
            draw::scale_color(Color32::from_rgb(235, 235, 235), k),
            draw::scale_color(Color32::from_rgb(200, 40, 30), k),
            draw::scale_color(Color32::from_rgb(255, 240, 120), k),
        ),
    };
    let round = if kind == VuFace::Paper || pal.rounding < 0.5 { 0.0 } else { pal.rounding.clamp(3.0, 8.0) };
    match kind {
        VuFace::Cream => {
            // Backlit cream face behind a dark bezel.
            p.rect_filled(r.expand(2.0), round + 1.0, Color32::from_black_alpha(200));
            p.rect_filled(r, round, draw::shade(cream, -0.18));
            draw::radial(
                p,
                pos2(r.center().x, r.top() + r.height() * 0.62),
                vec2(r.width() * 0.5, r.height() * 0.38),
                draw::shade(cream, 0.12),
                draw::fade(draw::shade(cream, -0.18), 0.0),
            );
        }
        VuFace::Paper => {
            p.rect_filled(r, 0.0, face);
            p.rect_stroke(r, 0.0, stroke(1.5, pal.text), egui::StrokeKind::Inside);
        }
        _ => {
            p.rect_filled(r, round, face);
            p.rect_stroke(r, round, stroke(1.0, pal.border), egui::StrokeKind::Inside);
        }
    }
    let span = 50f32.to_radians();
    let radius = ((r.width() * 0.5 - 14.0) / span.sin()).min(r.height() - 34.0).max(10.0);
    let pivot = pos2(r.center().x, r.top() + 22.0 + radius);
    let at = |t: f32, rr: f32| -> Pos2 {
        let a = -span + t * 2.0 * span;
        pivot + vec2(a.sin(), -a.cos()) * rr
    };
    let n = 64;
    let arc = |t0: f32, t1: f32, rr: f32| -> Vec<Pos2> { (0..=n).map(|i| at(t0 + (t1 - t0) * i as f32 / n as f32, rr)).collect() };
    let red_t = vu_t(sc, sc.red_from);
    let t = vu_t(sc, value);
    let heavy = kind == VuFace::Paper;
    draw::trace(p, pal, arc(0.0, red_t, radius * 0.86), if heavy { 2.5 } else { 1.5 }, ink);
    draw::trace(p, pal, arc(red_t, 1.0, radius * 0.86), 4.0, red);
    if kind == VuFace::Neon && t > 0.0 {
        // The swept part of the scale lights up behind the needle.
        draw::trace(p, pal, arc(0.0, t.min(1.0), radius * 0.80), 3.0, draw::fade(pal.primary, 0.85));
    }
    let label_font =
        |sz: f32| if pal.look.title_font == FontChoice::Default { FontId::proportional(sz) } else { draw::font_display(pal, sz) };
    for (v, label) in &sc.ticks {
        let tt = vu_t(sc, *v);
        let major = !label.is_empty();
        p.line_segment(
            [at(tt, radius * 0.86), at(tt, radius * if major { 0.93 } else { 0.9 })],
            stroke(if heavy { 1.6 } else { 1.2 }, if *v >= sc.red_from && *v > sc.min { red } else { ink }),
        );
        p.text(
            at(tt, radius * 1.0),
            Align2::CENTER_CENTER,
            label,
            label_font((radius * 0.085).clamp(8.0, 12.0)),
            if *v > sc.red_from { red } else { ink },
        );
    }
    p.text(pos2(r.center().x, pivot.y - radius * 0.42), Align2::CENTER_CENTER, sc.unit, label_font((radius * 0.13).clamp(9.0, 18.0)), ink);
    p.text(r.left_bottom() + vec2(6.0, -4.0), Align2::LEFT_BOTTOM, label, label_font(11.0), ink);
    let tip = at(t, radius * 0.95);
    let base = at(t, radius * 0.25);
    if kind == VuFace::Cream {
        p.line_segment([base + vec2(2.0, 3.0), tip + vec2(2.0, 3.0)], stroke(2.0, Color32::from_black_alpha(45)));
    }
    let nw = match kind {
        VuFace::Paper => 2.2,
        VuFace::Cream => 1.4,
        _ => 1.6,
    };
    draw::trace(p, pal, vec![base, tip], nw, needle);
    if kind == VuFace::Cream {
        // Needle pivot cover.
        let pc = pos2(r.center().x, r.bottom() - 2.0);
        let half = (r.width() * 0.18).min(40.0);
        p.add(Shape::convex_polygon(
            vec![
                pos2(pc.x - half, pc.y),
                pos2(pc.x - half * 0.55, pc.y - 12.0),
                pos2(pc.x + half * 0.55, pc.y - 12.0),
                pos2(pc.x + half, pc.y),
            ],
            Color32::from_rgb(26, 22, 18),
            stroke(1.0, Color32::from_black_alpha(200)),
        ));
    }
    // Indicators.
    let led_c = if led { red } else { draw::mix(face, Color32::BLACK, 0.25) };
    if led && pal.glow > 0.0 {
        p.circle_filled(r.right_top() + vec2(-12.0, 12.0), 8.0, draw::fade(red, 0.25 * pal.glow));
    }
    p.circle_filled(r.right_top() + vec2(-12.0, 12.0), 4.0, led_c);
    p.text(r.right_top() + vec2(-20.0, 12.0), Align2::RIGHT_CENTER, "PEAK", FontId::proportional(8.5), ink);
    if clip {
        p.text(r.right_bottom() + vec2(-6.0, -4.0), Align2::RIGHT_BOTTOM, "CLIP", FontId::proportional(10.0), red);
    }
    let reading = if value < sc.min - 1.5 { "-inf".to_owned() } else { format!("{value:+.1}") };
    let reading_color = if kind == VuFace::Cream { draw::scale_color(Color32::from_rgb(232, 221, 194), k) } else { ink };
    p.text(
        pos2(r.center().x, r.bottom() - 4.0),
        Align2::CENTER_BOTTOM,
        reading,
        FontId::monospace(if kind == VuFace::Cream { 9.5 } else { 11.0 }),
        reading_color,
    );
}
pub fn draw_vu(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.vu;
    let vu = &mc.an.vu;
    let p = ui.painter_at(rect);
    draw::title(&p, rect, pal, &format!("{}  ·  {:.0} dBFS = 0", s.kind.label(), s.calibration_dbfs));
    let body = Rect::from_min_max(rect.min + vec2(6.0, 20.0), rect.max - vec2(6.0, 6.0));
    let sc = vu_scale(s.kind);
    let rel = |i: usize| vu.reading_db[i] - s.calibration_dbfs - sc.reference;
    let needles: Vec<(f32, &str, bool, bool)> = match s.channel {
        VuChannel::Stereo => vec![(rel(0), "L", vu.led[0] > 0.0, vu.clip[0] > 0.0), (rel(1), "R", vu.led[1] > 0.0, vu.clip[1] > 0.0)],
        VuChannel::Left => vec![(rel(0), "L", vu.led[0] > 0.0, vu.clip[0] > 0.0)],
        VuChannel::Right => vec![(rel(1), "R", vu.led[1] > 0.0, vu.clip[1] > 0.0)],
        VuChannel::Mid => vec![(rel(2), "M", vu.led[2] > 0.0, vu.clip[2] > 0.0)],
        VuChannel::Side => vec![(rel(3), "S", vu.led[3] > 0.0, vu.clip[3] > 0.0)],
        VuChannel::LrMax => vec![(rel(0).max(rel(1)), "L/R", vu.led[0].max(vu.led[1]) > 0.0, vu.clip[0].max(vu.clip[1]) > 0.0)],
    };
    let n = needles.len() as f32;
    let side_by_side = body.width() / n > body.height() * 0.9 || body.height() / n < 70.0;
    let classic = s.kind == VuKind::Vu;
    for (i, (v, label, led, clip)) in needles.iter().enumerate() {
        let r = if side_by_side {
            let w = (body.width() - 6.0 * (n - 1.0)) / n;
            Rect::from_min_size(pos2(body.left() + i as f32 * (w + 6.0), body.top()), vec2(w, body.height()))
        } else {
            let h = (body.height() - 6.0 * (n - 1.0)) / n;
            Rect::from_min_size(pos2(body.left(), body.top() + i as f32 * (h + 6.0)), vec2(body.width(), h))
        };
        // Keep a sensible aspect ratio.
        let w = r.width().min(r.height() * 1.9);
        let h = r.height().min(r.width() * 0.75);
        let face = Rect::from_center_size(r.center(), vec2(w, h));
        if face.width() > 40.0 && face.height() > 40.0 {
            vu_face(&p, pal, face, &sc, *v, label, *led, *clip, classic);
        }
    }
    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if body.contains(pos) {
                let text = format!(
                    "L {} dBFS   R {} dBFS\nM {} dBFS   S {} dBFS\ncalibration {:.0} dBFS (sine peak)",
                    fmt_db(vu.reading_db[0]),
                    fmt_db(vu.reading_db[1]),
                    fmt_db(vu.reading_db[2]),
                    fmt_db(vu.reading_db[3]),
                    s.calibration_dbfs
                );
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
}
