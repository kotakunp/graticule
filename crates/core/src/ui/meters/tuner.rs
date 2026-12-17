use crate::ui::draw::{self, stroke, with_alpha};
use crate::ui::ModuleCtx;
use crate::util::{fmt_freq_precise, NOTE_NAMES};
use egui::{pos2, vec2, Align2, FontId, Id, Mesh, Pos2, Rect, Response, Shape, Ui};

pub fn draw_tuner(ui: &mut Ui, rect: Rect, _resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.tuner;
    let t = &mc.an.tuner;
    let p = ui.painter_at(rect);
    draw::title(&p, rect, pal, &format!("TUNER  ·  {}  ·  A4 = {:.1} Hz", s.signal.label(), s.a4_hz));
    let mut body = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 6.0));
    let hist = if s.show_history && body.height() > 150.0 {
        let (top, bottom) = draw::split_bottom(body, (body.height() * 0.38).min(160.0), 6.0);
        body = top;
        Some(bottom)
    } else {
        None
    };
    let cents = t.cents_smoothed;
    let in_tune = cents.abs() < 5.0;
    let color = if t.midi.is_none() {
        pal.dim
    } else if in_tune {
        pal.good
    } else if cents.abs() < 15.0 {
        pal.warn
    } else {
        pal.bad
    };

    // Note name.
    let (note_r, rest) = draw::split_top(body, body.height() * 0.5, 4.0);
    let (name, octave) = match t.midi {
        Some(m) => {
            let n = m.round() as i32;
            (NOTE_NAMES[n.rem_euclid(12) as usize].to_owned(), format!("{}", n.div_euclid(12) - 1))
        }
        None => ("-".to_owned(), String::new()),
    };
    let size = (note_r.height() * 0.85).clamp(14.0, 96.0);
    let nr = p.text(note_r.center(), Align2::CENTER_CENTER, &name, draw::font_hero(pal, size), color);
    p.text(pos2(nr.right() + 2.0, nr.bottom() - size * 0.15), Align2::LEFT_BOTTOM, octave, draw::font_hero(pal, size * 0.4), color);
    if let Some(f) = t.freq {
        p.text(pos2(note_r.right(), note_r.top()), Align2::RIGHT_TOP, fmt_freq_precise(f), FontId::monospace(11.0), pal.text);
        p.text(
            pos2(note_r.right(), note_r.top() + 14.0),
            Align2::RIGHT_TOP,
            format!("{:+.1} cents", cents),
            FontId::monospace(11.0),
            color,
        );
        p.text(
            pos2(note_r.left(), note_r.top()),
            Align2::LEFT_TOP,
            format!("confidence {:.0}%", t.confidence * 100.0),
            FontId::proportional(10.0),
            pal.dim,
        );
    }

    // Cents meter.
    let meter = Rect::from_min_max(
        pos2(rest.left() + 10.0, rest.top() + 4.0),
        pos2(rest.right() - 10.0, rest.top() + (rest.height() * 0.45).clamp(14.0, 40.0)),
    );
    let cx = |c: f32| meter.center().x + c.clamp(-50.0, 50.0) / 50.0 * meter.width() / 2.0;
    p.rect_filled(meter, 3.0, pal.well(0.35));
    p.rect_filled(Rect::from_min_max(pos2(cx(-5.0), meter.top()), pos2(cx(5.0), meter.bottom())), 0.0, with_alpha(pal.good, 0.25));
    for c in (-50..=50).step_by(10) {
        let x = cx(c as f32);
        let h = if c == 0 { meter.height() } else { meter.height() * 0.4 };
        p.line_segment([pos2(x, meter.bottom() - h), pos2(x, meter.bottom())], stroke(1.0, pal.grid_strong));
        if c % 25 == 0 || c == 0 {
            draw::small(&p, pos2(x, meter.bottom() + 2.0), Align2::CENTER_TOP, format!("{c:+}"), pal.dim);
        }
    }
    // Strobe: stripes drift at a speed proportional to the error.
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let id = Id::new("mb-tuner-strobe");
    let mut phase: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    if t.midi.is_some() {
        phase = (phase + cents * dt * 1.2).rem_euclid(1.0);
    }
    ui.ctx().data_mut(|d| d.insert_temp(id, phase));
    let strobe = Rect::from_min_max(
        pos2(meter.left(), meter.bottom() + 16.0),
        pos2(meter.right(), (meter.bottom() + 16.0 + 10.0).min(rest.bottom())),
    );
    if strobe.height() > 4.0 && t.midi.is_some() {
        let period = 24.0;
        let mut mesh = Mesh::default();
        let mut x = strobe.left() - period + phase * period;
        while x < strobe.right() {
            let a = x.max(strobe.left());
            let b = (x + period / 2.0).min(strobe.right());
            if b > a {
                draw::add_rect(&mut mesh, Rect::from_min_max(pos2(a, strobe.top()), pos2(b, strobe.bottom())), with_alpha(color, 0.7));
            }
            x += period;
        }
        p.add(mesh);
    }
    if t.midi.is_some() {
        let x = cx(cents);
        p.add(Shape::convex_polygon(
            vec![pos2(x, meter.bottom()), pos2(x - 5.0, meter.top() - 2.0), pos2(x + 5.0, meter.top() - 2.0)],
            color,
            stroke(1.0, pal.bg),
        ));
    } else {
        p.text(meter.center(), Align2::CENTER_CENTER, "play a note", FontId::proportional(11.0), pal.dim);
    }

    // History.
    if let Some(h) = hist {
        p.rect_filled(h, 3.0, pal.well(0.3));
        let center = t.midi.map(|m| m.round()).or_else(|| t.history.iter().rev().flatten().next().map(|m| m.round())).unwrap_or(60.0);
        let lo = center - 3.0;
        let hi = center + 3.0;
        let y = |m: f32| h.bottom() - (m - lo) / (hi - lo) * h.height();
        for n in (lo as i32)..=(hi as i32) {
            let yy = y(n as f32);
            p.line_segment(
                [pos2(h.left(), yy), pos2(h.right(), yy)],
                stroke(1.0, if n as f32 == center { pal.grid_strong } else { pal.grid }),
            );
            draw::small(
                &p,
                pos2(h.left() + 3.0, yy),
                Align2::LEFT_CENTER,
                format!("{}{}", NOTE_NAMES[n.rem_euclid(12) as usize], n.div_euclid(12) - 1),
                pal.dim,
            );
        }
        let cap = 300.0;
        let n = t.history.len();
        let mut seg: Vec<Pos2> = Vec::new();
        for (i, m) in t.history.iter().enumerate() {
            let x = h.right() - (n - 1 - i) as f32 / cap * h.width();
            match m {
                Some(m) if *m > lo - 1.0 && *m < hi + 1.0 => seg.push(pos2(x, y(*m).clamp(h.top(), h.bottom()))),
                _ => {
                    if seg.len() > 1 {
                        draw::trace(&p, pal, std::mem::take(&mut seg), 1.5, pal.primary);
                    }
                    seg.clear();
                }
            }
        }
        if seg.len() > 1 {
            draw::trace(&p, pal, seg, 1.5, pal.primary);
        }
    }
}
