use super::draw::{self, stroke, with_alpha};
use super::{editors, ModuleCtx};
use crate::analysis::waveform::{WaveCol, WAVE_COLS};
use crate::settings::{AmpScale, Signal, Timecode, WaveColor};
use crate::util::{db_to_gain, fmt_db, gain_to_db};
use egui::{pos2, vec2, Align2, Color32, Mesh, Pos2, Rect, Response, Shape, Ui};

/// Aggregates the columns that fall on one pixel.
fn merge(cols: &[&WaveCol]) -> Option<WaveCol> {
    let mut out: Option<WaveCol> = None;
    let mut n = 0.0;
    for c in cols.iter().filter(|c| c.valid) {
        n += 1.0;
        match &mut out {
            None => out = Some(**c),
            Some(o) => {
                o.min = o.min.min(c.min);
                o.max = o.max.max(c.max);
                o.min2 = o.min2.min(c.min2);
                o.max2 = o.max2.max(c.max2);
                o.rms = o.rms.max(c.rms);
                for b in 0..3 {
                    o.bands[b] += c.bands[b];
                }
            }
        }
    }
    if let Some(o) = &mut out {
        for b in 0..3 {
            o.bands[b] /= n;
        }
    }
    out
}

pub fn draw(ui: &mut Ui, rect: Rect, resp: &Response, mc: &mut ModuleCtx) {
    let pal = mc.pal;
    let s = &mc.s.waveform;
    let an = &mc.an.waveform;
    let sr = mc.an.sample_rate.max(1.0);
    let p = ui.painter_at(rect);
    let mode = if s.loop_mode {
        if an.loop_has_beat {
            format!("loop {} beats", s.loop_beats)
        } else {
            format!("loop {:.1} s", s.time_span_s)
        }
    } else {
        format!("{:.1} s", s.time_span_s)
    };
    let sec = s.secondary.map(|x| format!(" + {}", x.label())).unwrap_or_default();
    draw::title(&p, rect, pal, &format!("WAVEFORM  ·  {}{}  ·  {}  ·  {}", s.primary.label(), sec, mode, s.color.label()));
    let band_h = if s.band_history { 22.0 } else { 0.0 };
    let tc_h = if s.timecode != Timecode::Off { 12.0 } else { 0.0 };
    let plot = Rect::from_min_max(rect.min + vec2(8.0, 20.0), rect.max - vec2(8.0, 6.0 + band_h + tc_h));
    if plot.width() < 20.0 || plot.height() < 16.0 {
        return;
    }
    let mid = plot.center().y;
    let half = plot.height() / 2.0;
    let gain = db_to_gain(s.gain_db);
    let amp = |v: f32| -> f32 {
        match s.amplitude {
            AmpScale::Linear => (v * gain).clamp(-1.0, 1.0),
            AmpScale::Db => {
                let d = ((gain_to_db(v.abs() * gain) + 60.0) / 60.0).clamp(0.0, 1.0);
                d * v.signum()
            }
        }
    };
    // Amplitude grid.
    p.line_segment([pos2(plot.left(), mid), pos2(plot.right(), mid)], stroke(1.0, pal.grid_strong));
    for lv in [0.5f32, 1.0] {
        let y = half * lv;
        for yy in [mid - y, mid + y] {
            p.line_segment([pos2(plot.left(), yy), pos2(plot.right(), yy)], stroke(1.0, pal.grid));
        }
    }

    let px = plot.width().floor().max(1.0) as usize;
    let mut merged: Vec<Option<WaveCol>> = Vec::with_capacity(px);
    let mut buf: Vec<&WaveCol> = Vec::new();
    // Horizontal offset of every pixel column (sub-pixel scrolling).
    let mut off = 0.0f32;
    if s.loop_mode {
        for i in 0..px {
            let a = i * WAVE_COLS / px;
            let b = ((i + 1) * WAVE_COLS / px).max(a + 1);
            buf.clear();
            buf.extend((a..b.min(WAVE_COLS)).map(|j| &an.cols[j]));
            merged.push(merge(&buf));
        }
    } else {
        // Pixel bins are fixed in absolute time, so a peak keeps its shape while it scrolls
        // instead of shimmering as bin boundaries slide over it.
        let r = WAVE_COLS as f64 / px as f64;
        let written = an.written as i64;
        let base = written - WAVE_COLS as i64;
        let newest = an.written as f64 + an.progress() as f64;
        let last_bin = ((written - 1).max(0) as f64 / r).floor() as i64;
        for i in 0..px {
            let b = last_bin - (px - 1 - i) as i64;
            let a0 = (b as f64 * r).ceil() as i64;
            let a1 = (((b + 1) as f64 * r).ceil() as i64).max(a0 + 1);
            buf.clear();
            buf.extend((a0.max(base).max(0)..a1.min(written)).map(|a| an.scroll_col((a - base) as usize)));
            merged.push(merge(&buf));
        }
        off = (plot.width() - px as f32) + 1.0 - (newest / r - last_bin as f64) as f32;
    }

    let mut mesh = Mesh::default();
    let mut sec_hi: Vec<Pos2> = Vec::new();
    let mut sec_lo: Vec<Pos2> = Vec::new();
    for (i, c) in merged.iter().enumerate() {
        let Some(c) = c else { continue };
        let x0 = plot.left() + i as f32 + off;
        let x1 = x0 + 1.0;
        let col_rect = |lo: f32, hi: f32| {
            let y0 = mid - amp(hi) * half;
            let y1 = mid - amp(lo) * half;
            Rect::from_min_max(pos2(x0, y0.min(y1 - 0.5)), pos2(x1, y1.max(y0 + 0.5)))
        };
        match s.color {
            WaveColor::Stacked => {
                let k = std::f32::consts::SQRT_2;
                for (b, color) in [(0usize, pal.low), (1, pal.mid), (2, pal.high)] {
                    let v = c.bands[b] * k;
                    draw::add_rect(&mut mesh, col_rect(-v, v), with_alpha(color, 0.92));
                }
            }
            _ => {
                let color = match s.color {
                    WaveColor::MultiBand => draw::band_color(pal, c.bands[0], c.bands[1] * 1.6, c.bands[2] * 2.6),
                    WaveColor::ColorMap => s.color_map.eval((gain_to_db(c.rms * gain) + 60.0) / 60.0),
                    _ => pal.primary,
                };
                draw::add_rect(&mut mesh, col_rect(c.min, c.max), color);
                if s.show_rms {
                    draw::add_rect(&mut mesh, col_rect(-c.rms, c.rms), draw::mix(color, Color32::WHITE, 0.35));
                }
            }
        }
        if s.secondary.is_some() {
            sec_hi.push(pos2(x0 + 0.5, mid - amp(c.max2) * half));
            sec_lo.push(pos2(x0 + 0.5, mid - amp(c.min2) * half));
        }
    }
    p.add(mesh);
    if s.secondary.is_some() {
        let c = with_alpha(pal.secondary, 0.85);
        p.add(Shape::line(sec_hi, stroke(1.0, c)));
        p.add(Shape::line(sec_lo, stroke(1.0, c)));
    }

    // Band history lanes.
    if s.band_history {
        let lanes = Rect::from_min_max(pos2(plot.left(), plot.bottom() + 3.0), pos2(plot.right(), plot.bottom() + 3.0 + band_h - 4.0));
        let lh = lanes.height() / 3.0;
        let mut mesh = Mesh::default();
        for (i, c) in merged.iter().enumerate() {
            let Some(c) = c else { continue };
            let x0 = lanes.left() + i as f32 + off;
            for (b, color) in [(2usize, pal.high), (1, pal.mid), (0, pal.low)].iter().enumerate() {
                let lvl = ((gain_to_db(c.bands[color.0] * gain) + 48.0) / 48.0).clamp(0.0, 1.0);
                let y = lanes.top() + b as f32 * lh;
                draw::add_rect(&mut mesh, Rect::from_min_max(pos2(x0, y), pos2(x0 + 1.0, y + lh - 1.0)), with_alpha(color.1, lvl));
            }
        }
        p.add(mesh);
        for (b, l) in ["H", "M", "L"].iter().enumerate() {
            draw::small(&p, pos2(lanes.left() + 2.0, lanes.top() + b as f32 * lh + lh * 0.5), Align2::LEFT_CENTER, l, pal.dim);
        }
    }

    // Timecode.
    let tc_y = rect.bottom() - 6.0 - tc_h;
    let bpb = mc.src.transport.beats_per_bar().max(1.0) as f32;
    let span = an.samples_per_col as f32 * WAVE_COLS as f32 / sr;
    match s.timecode {
        Timecode::Bars if merged.iter().flatten().any(|c| c.beat.is_finite()) => {
            let mut last: Option<f32> = None;
            let mut last_label_x = f32::MIN;
            for (i, c) in merged.iter().enumerate() {
                let Some(c) = c else { continue };
                if !c.beat.is_finite() {
                    last = None;
                    continue;
                }
                if let Some(prev) = last {
                    let x = plot.left() + i as f32 + off;
                    if c.beat.floor() != prev.floor() && c.beat > prev {
                        let beat = c.beat.floor();
                        let bar = (beat / bpb).floor();
                        let is_bar = (beat / bpb).fract() < 1e-3;
                        let col = if is_bar { with_alpha(pal.text, 0.35) } else { with_alpha(pal.text, 0.1) };
                        p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.0, col));
                        if is_bar && x - last_label_x > 26.0 {
                            draw::small(&p, pos2(x + 2.0, tc_y), Align2::LEFT_TOP, format!("{}", bar as i64 + 1), pal.dim);
                            last_label_x = x;
                        }
                    }
                }
                last = Some(c.beat);
            }
        }
        Timecode::Off => {}
        _ => {
            let step = crate::util::nice_step(span / 6.0).max(0.01);
            let mut t = 0.0;
            while t <= span + 1e-4 {
                let x = if s.loop_mode { plot.left() + t / span * plot.width() } else { plot.right() - t / span * plot.width() };
                p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.0, with_alpha(pal.text, 0.08)));
                let label = if s.loop_mode { format!("{t:.2}s") } else { format!("-{t:.1}s") };
                draw::small(
                    &p,
                    pos2(x, tc_y),
                    if t == 0.0 && !s.loop_mode { Align2::RIGHT_TOP } else { Align2::CENTER_TOP },
                    label,
                    pal.dim,
                );
                t += step;
            }
        }
    }

    if s.loop_mode {
        let x = plot.left() + an.write as f32 / WAVE_COLS as f32 * plot.width();
        p.line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], stroke(1.5, pal.text));
    }

    if mc.hover_enabled() {
        if let Some(pos) = resp.hover_pos() {
            if plot.contains(pos) {
                let i = ((pos.x - plot.left()) as usize).min(merged.len().saturating_sub(1));
                p.line_segment([pos2(pos.x, plot.top()), pos2(pos.x, plot.bottom())], stroke(1.0, with_alpha(pal.text, 0.3)));
                let frac = (pos.x - plot.left()) / plot.width();
                let mut text =
                    if s.loop_mode { format!("{:.3} s into loop", frac * span) } else { format!("-{:.3} s", (1.0 - frac) * span) };
                if let Some(Some(c)) = merged.get(i) {
                    if c.beat.is_finite() {
                        let bar = (c.beat / bpb).floor() as i64 + 1;
                        let beat = (c.beat % bpb).floor() as i64 + 1;
                        text += &format!("\nbar {bar}.{beat}");
                    }
                    text += &format!(
                        "\npeak {} dB\nrms  {} dB\nL {}  M {}  H {}",
                        fmt_db(gain_to_db(c.max.abs().max(c.min.abs()))),
                        fmt_db(gain_to_db(c.rms)),
                        fmt_db(gain_to_db(c.bands[0])),
                        fmt_db(gain_to_db(c.bands[1])),
                        fmt_db(gain_to_db(c.bands[2]))
                    );
                }
                draw::readout(&p, pal, pos, rect, text);
            }
        }
    }
}

pub fn menu(ui: &mut Ui, mc: &mut ModuleCtx) {
    let s = &mut mc.s.waveform;
    ui.menu_button("Signal", |ui| {
        for &sig in Signal::ALL {
            ui.radio_value(&mut s.primary, sig, sig.label());
        }
        ui.separator();
        ui.label("Overlay");
        ui.radio_value(&mut s.secondary, None, "None");
        for &sig in Signal::ALL {
            ui.radio_value(&mut s.secondary, Some(sig), sig.label());
        }
    });
    ui.menu_button("Coloring", |ui| {
        for &c in WaveColor::ALL {
            ui.radio_value(&mut s.color, c, c.label());
        }
        if s.color == WaveColor::ColorMap {
            ui.separator();
            editors::color_map_choices(ui, &mut s.color_map, mc.st);
        }
    });
    ui.menu_button("Time span", |ui| {
        for v in [0.5f32, 1.0, 2.0, 4.0, 8.0, 16.0, 30.0, 60.0] {
            ui.radio_value(&mut s.time_span_s, v, format!("{v} s"));
        }
    });
    ui.checkbox(&mut s.loop_mode, "Loop (sync to host bars)");
    if s.loop_mode {
        ui.menu_button("Loop length", |ui| {
            for v in [1.0f32, 2.0, 4.0, 8.0, 16.0, 32.0] {
                ui.radio_value(&mut s.loop_beats, v, format!("{v} beats"));
            }
        });
    }
    ui.menu_button("Timecode", |ui| {
        for &t in Timecode::ALL {
            ui.radio_value(&mut s.timecode, t, t.label());
        }
    });
    ui.menu_button("Amplitude", |ui| {
        for &a in AmpScale::ALL {
            ui.radio_value(&mut s.amplitude, a, a.label());
        }
        ui.add(egui::Slider::new(&mut s.gain_db, -12.0..=36.0).text("Gain dB"));
    });
    ui.checkbox(&mut s.show_rms, "RMS envelope");
    ui.checkbox(&mut s.band_history, "Band lanes (low / mid / high)");
    if ui.button("Clear").clicked() {
        mc.an.waveform.clear();
        ui.close_menu();
    }
}
