//! Typography: the embedded fonts and the font families the drawing code asks for.

use crate::theme::FontChoice;
use egui::epaint::text::{FontData, FontDefinitions, FontTweak};
use egui::FontFamily;
use std::sync::Arc;

/// Headings, titles and the wordmark.
pub const DISPLAY: &str = "mb-display";
/// Big numeric readouts.
pub const NUMERALS: &str = "mb-numerals";

const SHARE_TECH_MONO: &[u8] = include_bytes!("../../assets/fonts/ShareTechMono-Regular.ttf");
const VT323: &[u8] = include_bytes!("../../assets/fonts/VT323-Regular.ttf");
const SPACE_GROTESK_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/SpaceGrotesk-Medium.ttf");
const SPACE_GROTESK_BOLD: &[u8] = include_bytes!("../../assets/fonts/SpaceGrotesk-Bold.ttf");
const JETBRAINS_MONO: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf");
const BARLOW_CONDENSED: &[u8] = include_bytes!("../../assets/fonts/BarlowCondensed-SemiBold.ttf");
const IBM_PLEX_MONO: &[u8] = include_bytes!("../../assets/fonts/IBMPlexMono-Medium.ttf");
const DSEG7: &[u8] = include_bytes!("../../assets/fonts/DSEG7Classic-Bold.ttf");
const ARCHIVO: &[u8] = include_bytes!("../../assets/fonts/Archivo-Medium.ttf");
const ARCHIVO_BLACK: &[u8] = include_bytes!("../../assets/fonts/ArchivoBlack-Regular.ttf");
const SPACE_MONO: &[u8] = include_bytes!("../../assets/fonts/SpaceMono-Regular.ttf");

#[derive(Clone, Copy)]
struct Face {
    bytes: &'static [u8],
    scale: f32,
    y: f32,
}

fn face(f: FontChoice) -> Option<Face> {
    let (bytes, scale, y) = match f {
        FontChoice::Default => return None,
        FontChoice::ShareTechMono => (SHARE_TECH_MONO, 1.0, 0.0),
        FontChoice::Vt323 => (VT323, 1.32, -0.06),
        FontChoice::SpaceGrotesk => (SPACE_GROTESK_MEDIUM, 1.0, 0.0),
        FontChoice::SpaceGroteskBold => (SPACE_GROTESK_BOLD, 1.0, 0.0),
        FontChoice::JetBrainsMono => (JETBRAINS_MONO, 0.95, 0.0),
        FontChoice::BarlowCondensed => (BARLOW_CONDENSED, 1.14, -0.02),
        FontChoice::IbmPlexMono => (IBM_PLEX_MONO, 0.95, 0.0),
        FontChoice::Dseg7 => (DSEG7, 0.86, 0.04),
        FontChoice::Archivo => (ARCHIVO, 1.0, 0.0),
        FontChoice::ArchivoBlack => (ARCHIVO_BLACK, 1.0, 0.0),
        FontChoice::SpaceMono => (SPACE_MONO, 0.92, 0.0),
    };
    Some(Face { bytes, scale, y })
}

/// Font definitions for [text, titles, numbers, mono]. The named families always exist, so
/// drawing code can use them with any choice.
pub fn definitions(fonts: [FontChoice; 4]) -> FontDefinitions {
    let mut d = FontDefinitions::default();
    let prop = d.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mono = d.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let [text_f, title_f, num_f, mono_f] = fonts.map(face);
    let mut add = |name: &str, f: Option<Face>, fallback: &[String]| -> Vec<String> {
        let mut list = Vec::new();
        if let Some(f) = f {
            let data = FontData::from_static(f.bytes).tweak(FontTweak {
                scale: f.scale,
                y_offset_factor: f.y,
                ..Default::default()
            });
            d.font_data.insert(name.to_owned(), Arc::new(data));
            list.push(name.to_owned());
        }
        list.extend(fallback.iter().cloned());
        list
    };
    let body = add("mb-body", text_f, &prop);
    let mono_list = add("mb-mono", mono_f, &mono);
    let display = add("mb-display-face", title_f, &body);
    let numerals = add("mb-numerals-face", num_f, &mono_list);
    d.families.insert(FontFamily::Proportional, body);
    d.families.insert(FontFamily::Monospace, mono_list);
    d.families.insert(FontFamily::Name(DISPLAY.into()), display);
    d.families.insert(FontFamily::Name(NUMERALS.into()), numerals);
    d
}

pub fn has_named_families(ctx: &egui::Context) -> bool {
    let want = FontFamily::Name(DISPLAY.into());
    ctx.fonts(|f| f.families().contains(&want))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Skin;

    #[test]
    fn every_style_defines_all_families() {
        for &skin in Skin::ALL {
            let d = definitions(skin.look().fonts());
            for fam in [
                FontFamily::Proportional,
                FontFamily::Monospace,
                FontFamily::Name(DISPLAY.into()),
                FontFamily::Name(NUMERALS.into()),
            ] {
                let list = d.families.get(&fam).expect("family");
                assert!(!list.is_empty());
                assert!(list.iter().all(|n| d.font_data.contains_key(n)), "{skin:?} {fam:?}");
            }
        }
    }

    #[test]
    fn every_font_loads() {
        for &f in FontChoice::ALL {
            let fonts = egui::epaint::text::Fonts::new(1.0, 1024, definitions([f; 4]));
            for fam in [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name(DISPLAY.into()), FontFamily::Name(NUMERALS.into())] {
                let g = fonts.layout_no_wrap("Ag0-.".into(), egui::FontId::new(14.0, fam), egui::Color32::WHITE);
                assert!(g.size().x > 1.0, "{f:?}");
            }
        }
    }
}
