//! Single registry of everything that varies per module: drawing, context menu and settings tab.
//! Keeping all three in one descriptor makes missing a module a compile/test failure instead of a
//! silently empty view.

use super::meters;
use super::settings_ui::SettingsTab;
use super::{scope, spectrogram, spectrum, stereo, waveform, ModuleCtx};
use crate::settings::ModuleKind;
use egui::{Rect, Response, Ui};

pub struct ModuleDescriptor {
    pub draw: fn(&mut Ui, Rect, &Response, &mut ModuleCtx),
    pub menu: fn(&mut Ui, &mut ModuleCtx),
    pub tab: SettingsTab,
}

static SPECTRUM: ModuleDescriptor = ModuleDescriptor { draw: spectrum::draw, menu: spectrum::menu, tab: SettingsTab::Spectrum };
static SPECTROGRAM: ModuleDescriptor = ModuleDescriptor { draw: spectrogram::draw, menu: spectrogram::menu, tab: SettingsTab::Spectrogram };
static WAVEFORM: ModuleDescriptor = ModuleDescriptor { draw: waveform::draw, menu: waveform::menu, tab: SettingsTab::Waveform };
static OSCILLOSCOPE: ModuleDescriptor = ModuleDescriptor { draw: scope::draw, menu: scope::menu, tab: SettingsTab::Oscilloscope };
static STEREOMETER: ModuleDescriptor = ModuleDescriptor { draw: stereo::draw, menu: stereo::menu, tab: SettingsTab::Stereo };
static LOUDNESS: ModuleDescriptor =
    ModuleDescriptor { draw: meters::draw_loudness, menu: meters::loudness_menu, tab: SettingsTab::Loudness };
static VU: ModuleDescriptor = ModuleDescriptor { draw: meters::draw_vu, menu: meters::vu_menu, tab: SettingsTab::Vu };
static TUNER: ModuleDescriptor = ModuleDescriptor { draw: meters::draw_tuner, menu: meters::tuner_menu, tab: SettingsTab::Tuner };
static HISTORY: ModuleDescriptor = ModuleDescriptor { draw: meters::draw_history, menu: meters::history_menu, tab: SettingsTab::History };
static REPORT: ModuleDescriptor = ModuleDescriptor { draw: meters::draw_report, menu: meters::report_menu, tab: SettingsTab::Report };

pub fn descriptor(m: ModuleKind) -> &'static ModuleDescriptor {
    match m {
        ModuleKind::Spectrum => &SPECTRUM,
        ModuleKind::Spectrogram => &SPECTROGRAM,
        ModuleKind::Waveform => &WAVEFORM,
        ModuleKind::Oscilloscope => &OSCILLOSCOPE,
        ModuleKind::Stereometer => &STEREOMETER,
        ModuleKind::Loudness => &LOUDNESS,
        ModuleKind::Vu => &VU,
        ModuleKind::Tuner => &TUNER,
        ModuleKind::History => &HISTORY,
        ModuleKind::Report => &REPORT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_draw(_: &mut Ui, _: Rect, _: &Response, _: &mut ModuleCtx) {}

    #[test]
    fn every_module_has_a_unique_tab_and_non_null_hooks() {
        let mut tabs = Vec::new();
        for &m in ModuleKind::ALL {
            let d = descriptor(m);
            assert!(!std::ptr::fn_addr_eq(d.draw, dummy_draw as fn(&mut Ui, Rect, &Response, &mut ModuleCtx)));
            assert!(!tabs.contains(&d.tab), "duplicate settings tab {:?} for {m:?}", d.tab);
            tabs.push(d.tab);
        }
        assert_eq!(tabs.len(), ModuleKind::ALL.len());
    }
}
