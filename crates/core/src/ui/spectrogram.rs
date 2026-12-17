use super::draw::{self, stroke, with_alpha};
use super::{editors, ModuleCtx};
use crate::analysis::spectrogram::{SpectrogramAnalyzer, SG_COLS, SG_ROWS};
use crate::dsp::grid_band_max;
use crate::settings::{FreqScale, Orientation, SpecChannel, SpectrogramSettings};
use crate::theme::ColorMap;
use crate::util::{fmt_freq_precise, note_name, FreqAxis, SILENCE_DB};
use ecolor::Color32;
use egui::{pos2, vec2, Align2, ColorImage, Mesh, Rect, Response, TextureHandle, TextureOptions, Ui};

#[derive(Clone, PartialEq)]
struct RenderKey {
    channel: SpecChannel,
    orientation: Orientation,
    scale: FreqScale,
    min_freq: f32,
    max_freq: f32,
    min_db: f32,
    max_db: f32,
    map: ColorMap,
}

fn render_col(an: &SpectrogramAnalyzer, col: usize, key: &RenderKey, lut: &[Color32], out: &mut [Color32]) {
    let axis = FreqAxis::new(key.scale, key.min_freq, key.max_freq);
    let range = (key.max_db - key.min_db).max(1.0);
    let two = key.channel == SpecChannel::MidSide;
    let rows_per = if two { SG_ROWS / 2 } else { SG_ROWS };
    for (k, px) in out.iter_mut().enumerate().take(SG_ROWS) {
        // Row 0 is the lowest frequency; MidSide puts mid in the first half.
        let (which, r) = if two { (k / rows_per, k % rows_per) } else { (0, k) };
        let c = an.column_db(col, which);
        let v = if c.is_empty() {
            SILENCE_DB
        } else {
            let t0 = r as f32 / rows_per as f32;
            let t1 = (r + 1) as f32 / rows_per as f32;
            grid_band_max(c, axis.from_t(t0), axis.from_t(t1))
        };
        let t = ((v - key.min_db) / range).clamp(0.0, 1.0);
        *px = lut[(t * 255.0) as usize];
    }
}

fn column_image(an: &SpectrogramAnalyzer, col: usize, key: &RenderKey, lut: &[Color32]) -> ColorImage {
    let mut px = vec![Color32::BLACK; SG_ROWS];
    render_col(an, col, key, lut, &mut px);
    match key.orientation {
        // Texture row 0 is the top, so flip to put low frequencies at the bottom.
        Orientation::Horizontal => {
            px.reverse();
            ColorImage { size: [1, SG_ROWS], pixels: px }
        }
        Orientation::Vertical => ColorImage { size: [SG_ROWS, 1], pixels: px },
    }
}

fn full_image(an: &SpectrogramAnalyzer, key: &RenderKey, lut: &[Color32]) -> ColorImage {
    let mut col_px = vec![Color32::BLACK; SG_ROWS];
    match key.orientation {
        Orientation::Horizontal => {
            let mut img = ColorImage::new([SG_COLS, SG_ROWS], lut[0]);
            for col in 0..SG_COLS {
                render_col(an, col, key, lut, &mut col_px);
                for (r, &c) in col_px.iter().enumerate() {
                    img.pixels[(SG_ROWS - 1 - r) * SG_COLS + col] = c;
                }
            }
            img
        }
        Orientation::Vertical => {
            let mut img = ColorImage::new([SG_ROWS, SG_COLS], lut[0]);
            for col in 0..SG_COLS {
                render_col(an, col, key, lut, &mut col_px);
                img.pixels[col * SG_ROWS..(col + 1) * SG_ROWS].copy_from_slice(&col_px);
            }
            img
        }
    }
}

/// Texture mirror of the spectrogram analyzer. Rendering and pixel uploads live in the UI so
/// the analysis engine stays independent of egui.
#[derive(Default)]
pub struct SpectrogramTexture {
    tex: Option<TextureHandle>,
    key: Option<RenderKey>,
    lut: Vec<Color32>,
    generation: u64,
    applied: u64,
}

impl SpectrogramTexture {
    pub fn texture_id(&self) -> Option<egui::TextureId> {
        self.tex.as_ref().map(|t| t.id())
    }

    fn render_full(&mut self, ctx: &egui::Context, an: &SpectrogramAnalyzer, key: RenderKey) {
        let orientation_changed = self.key.as_ref().map(|k| k.orientation != key.orientation).unwrap_or(true);
        self.lut = key.map.lut();
        let img = full_image(an, &key, &self.lut);
        match &mut self.tex {
            Some(t) if !orientation_changed => t.set(img, TextureOptions::LINEAR),
            _ => self.tex = Some(ctx.load_texture("graticule-spectrogram", img, TextureOptions::LINEAR)),
        }
        self.key = Some(key);
        self.generation = an.generation();
        self.applied = an.produced();
    }

    pub fn sync(&mut self, ctx: &egui::Context, an: &SpectrogramAnalyzer, s: &SpectrogramSettings) {
        let key = RenderKey {
            channel: s.channel,
            orientation: s.orientation,
            scale: s.freq_scale,
            min_freq: s.min_freq,
            max_freq: s.max_freq,
            min_db: s.min_db,
            max_db: s.max_db,
            map: s.color_map.clone(),
        };
        let produced = an.produced();
        let generation = an.generation();
        if self.key.as_ref() != Some(&key) || self.generation != generation || produced < self.applied {
            self.render_full(ctx, an, key);
            return;
        }
        let new_cols = (produced - self.applied) as usize;
        if new_cols == 0 {
            return;
        }
        if new_cols >= SG_COLS {
            self.render_full(ctx, an, key);
            return;
        }
        let Some(t) = &mut self.tex else {
            self.render_full(ctx, an, key);
            return;
        };
        for i in 0..new_cols {
            let col = (an.write + SG_COLS - new_cols + i) % SG_COLS;
            let img = column_image(an, col, &key, &self.lut);
            let pos = match key.orientation {
                Orientation::Horizontal => [col, 0],
                Orientation::Vertical => [0, col],
            };
            t.set_partial(pos, img, TextureOptions::LINEAR);
        }
        self.applied = produced;
    }
}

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
    mc.st.spectrogram_tex.sync(ui.ctx(), &mc.an.spectrogram, &mc.s.spectrogram);
    let tex_id = mc.st.spectrogram_tex.texture_id();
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
    if let Some(tex) = tex_id {
        draw_texture(&p, tex, plot, an.write, s.orientation);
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
                let ft = if horizontal { (sub.bottom() - pos.y) / sub.height() } else { (pos.x - sub.left()) / sub.width() };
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
            draw::add_rect(
                &mut mesh,
                Rect::from_min_max(pos2(x0, lr.top()), pos2(x0 + lr.width() / 27.0 + 0.5, lr.bottom())),
                s.color_map.eval(t),
            );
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::spectrogram::SpectrogramAnalyzer;
    use crate::settings::SpectrogramSettings;

    fn key(orientation: Orientation) -> RenderKey {
        let s = SpectrogramSettings::default();
        RenderKey {
            channel: s.channel,
            orientation,
            scale: s.freq_scale,
            min_freq: s.min_freq,
            max_freq: s.max_freq,
            min_db: s.min_db,
            max_db: s.max_db,
            map: s.color_map.clone(),
        }
    }

    #[test]
    fn texture_layer_renders_both_orientations() {
        let an = SpectrogramAnalyzer::new();
        let horizontal = key(Orientation::Horizontal);
        let lut = horizontal.map.lut();
        let img = column_image(&an, 0, &horizontal, &lut);
        assert_eq!(img.size, [1, SG_ROWS]);
        assert_eq!(img.pixels.len(), SG_ROWS);

        let vertical = key(Orientation::Vertical);
        let img = column_image(&an, 0, &vertical, &lut);
        assert_eq!(img.size, [SG_ROWS, 1]);
        assert_eq!(img.pixels.len(), SG_ROWS);

        let full = full_image(&an, &horizontal, &lut);
        assert_eq!(full.size, [SG_COLS, SG_ROWS]);
        assert_eq!(full.pixels.len(), SG_COLS * SG_ROWS);
        let full_v = full_image(&an, &vertical, &lut);
        assert_eq!(full_v.size, [SG_ROWS, SG_COLS]);
        assert_eq!(full_v.pixels.len(), SG_COLS * SG_ROWS);
    }

    #[test]
    fn texture_sync_uploads_and_tracks_analyzer() {
        let ctx = egui::Context::default();
        let an = SpectrogramAnalyzer::new();
        let s = SpectrogramSettings::default();
        let mut tex = SpectrogramTexture::default();
        assert!(tex.texture_id().is_none());
        tex.sync(&ctx, &an, &s);
        assert!(tex.texture_id().is_some());
        assert_eq!(tex.generation, an.generation());
        assert_eq!(tex.applied, an.produced());
    }
}
