//! Command-line options.

use crate::config::SourceKind;
use graticule_core::settings::{LayoutKind, ModuleKind};
use graticule_core::testsignal::TestSignal;
use graticule_core::theme::Skin;
use graticule_core::ui::SettingsTab;

pub const HELP: &str = "\
Graticule - real-time audio visualizer

USAGE:
    graticule-app [OPTIONS]

OPTIONS:
    -c, --config <NAME>     Use a separate configuration profile. Run several windows
                            with different layouts by giving each its own profile.
    -p, --preset <NAME>     Load a saved preset at startup
    -s, --source <KIND>     system | input | server | test
    -d, --device <NAME>     Capture device (exact name or part of it)
        --test <SIGNAL>     music | sine | sweep | pink | white | phase | left | silence
    -m, --module <NAME>     Show a single module, e.g. spectrum, spectrogram, waveform,
                            oscilloscope, stereometer, loudness, vu, tuner, history, report
        --popout <NAME>     Open a module in its own window (repeatable)
    -l, --layout <NAME>     studio | quad | horizontal | vertical | grid | single
        --theme <NAME>      Built-in or saved theme, e.g. phosphor, neon, console,
                            editorial
        --style <NAME>      Look preset over the current colors: classic | phosphor |
                            neon | console | editorial
        --showcase          Every module at once (a 5 x 2 grid)
        --port <PORT>       Audio Server port
        --lan               Accept Audio Server streams from other computers
        --on-top            Keep the window above other windows
        --no-on-top
        --borderless        Hide the window frame (Alt+drag moves, edges resize)
        --fullscreen
        --opacity <0.1-1>   Window opacity (Windows)
        --bg-opacity <0-1>  Background opacity; meters stay solid (for overlays)
        --size <WxH>        Window size in points, e.g. 900x500
        --settings          Open the settings window on the App tab
        --settings-tab <NAME>
                            Open the settings window on a tab, e.g. theme, spectrum
        --snapshot <FILE>   Save a PNG of the window after startup, then exit
        --snapshot-delay <SECONDS>
        --background        Open without taking keyboard focus
        --list-devices      Print capture devices and exit
        --list-profiles     Print saved profiles and exit
    -h, --help              Print this help
    -V, --version           Print the version
";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cli {
    pub profile: Option<String>,
    pub preset: Option<String>,
    pub source: Option<SourceKind>,
    pub device: Option<String>,
    pub test: Option<TestSignal>,
    pub module: Option<ModuleKind>,
    pub layout: Option<LayoutKind>,
    pub theme: Option<String>,
    pub style: Option<Skin>,
    pub showcase: bool,
    pub popouts: Vec<ModuleKind>,
    pub port: Option<u16>,
    pub lan: bool,
    pub on_top: Option<bool>,
    pub borderless: bool,
    pub fullscreen: bool,
    pub opacity: Option<f32>,
    pub bg_opacity: Option<f32>,
    pub size: Option<[f32; 2]>,
    pub settings: bool,
    pub settings_tab: Option<SettingsTab>,
    pub snapshot: Option<String>,
    pub snapshot_delay: Option<f32>,
    pub background: bool,
    pub list_devices: bool,
    pub list_profiles: bool,
    pub help: bool,
    pub version: bool,
}

fn parse_source(v: &str) -> Option<SourceKind> {
    Some(match v.to_lowercase().as_str() {
        "system" | "loopback" | "output" => SourceKind::System,
        "input" | "mic" | "device" => SourceKind::Input,
        "server" | "network" | "plugin" => SourceKind::Server,
        "test" | "demo" => SourceKind::Test,
        _ => return None,
    })
}

fn parse_test(v: &str) -> Option<TestSignal> {
    Some(match v.to_lowercase().as_str() {
        "music" | "demo" => TestSignal::Music,
        "sine" | "1k" | "tone" => TestSignal::Sine1k,
        "sweep" => TestSignal::Sweep,
        "pink" => TestSignal::PinkNoise,
        "white" | "noise" => TestSignal::WhiteNoise,
        "phase" | "out-of-phase" => TestSignal::OutOfPhase,
        "left" => TestSignal::LeftOnly,
        "silence" | "off" => TestSignal::Silence,
        _ => return None,
    })
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn parse_module(v: &str) -> Option<ModuleKind> {
    let n = norm(v);
    if n.is_empty() {
        return None;
    }
    let alias = match n.as_str() {
        "scope" | "osc" => Some(ModuleKind::Oscilloscope),
        "stereo" | "goniometer" | "vectorscope" => Some(ModuleKind::Stereometer),
        "lufs" | "meters" | "levels" => Some(ModuleKind::Loudness),
        "ppm" => Some(ModuleKind::Vu),
        _ => None,
    };
    alias
        .or_else(|| ModuleKind::ALL.iter().copied().find(|m| norm(m.label()).starts_with(&n)))
        .or_else(|| ModuleKind::ALL.iter().copied().find(|m| norm(m.label()).contains(&n)))
}

fn parse_layout(v: &str) -> Option<LayoutKind> {
    let n = norm(v);
    if n.is_empty() {
        return None;
    }
    LayoutKind::ALL.iter().copied().find(|m| norm(m.label()).starts_with(&n))
}

fn parse_style(v: &str) -> Option<Skin> {
    let n = norm(v);
    if n.is_empty() {
        return None;
    }
    // Matches the short names ("console") as well as the labels ("Analog console").
    Skin::ALL.iter().copied().find(|k| norm(&format!("{k:?}")).starts_with(&n) || norm(k.label()).starts_with(&n))
}

impl Cli {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut cli = Cli::default();
        let mut it = args.into_iter();
        while let Some(arg) = it.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((f, v)) if f.starts_with("--") => (f.to_owned(), Some(v.to_owned())),
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| -> Result<String, String> {
                inline.clone().or_else(|| it.next()).ok_or_else(|| format!("{name} needs a value"))
            };
            match flag.as_str() {
                "-c" | "--config" | "--profile" => cli.profile = Some(value(&flag)?),
                "-p" | "--preset" => cli.preset = Some(value(&flag)?),
                "-s" | "--source" => {
                    let v = value(&flag)?;
                    cli.source = Some(parse_source(&v).ok_or_else(|| format!("Unknown source \"{v}\""))?);
                }
                "-d" | "--device" => cli.device = Some(value(&flag)?),
                "--test" => {
                    let v = value(&flag)?;
                    cli.test = Some(parse_test(&v).ok_or_else(|| format!("Unknown test signal \"{v}\""))?);
                }
                "-m" | "--module" => {
                    let v = value(&flag)?;
                    cli.module = Some(parse_module(&v).ok_or_else(|| format!("Unknown module \"{v}\""))?);
                }
                "--popout" => {
                    let v = value(&flag)?;
                    cli.popouts.push(parse_module(&v).ok_or_else(|| format!("Unknown module \"{v}\""))?);
                }
                "-l" | "--layout" => {
                    let v = value(&flag)?;
                    cli.layout = Some(parse_layout(&v).ok_or_else(|| format!("Unknown layout \"{v}\""))?);
                }
                "--theme" => cli.theme = Some(value(&flag)?),
                "--style" => {
                    let v = value(&flag)?;
                    cli.style = Some(parse_style(&v).ok_or_else(|| format!("Unknown style \"{v}\""))?);
                }
                "--showcase" => cli.showcase = true,
                "--port" => {
                    let v = value(&flag)?;
                    cli.port = Some(v.parse().map_err(|_| format!("Invalid port \"{v}\""))?);
                }
                "--opacity" => {
                    let v = value(&flag)?;
                    let o: f32 = v.parse().map_err(|_| format!("Invalid opacity \"{v}\""))?;
                    cli.opacity = Some(if o > 1.0 { o / 100.0 } else { o }.clamp(0.1, 1.0));
                }
                "--size" => {
                    let v = value(&flag)?;
                    let (w, h) = v.split_once(['x', 'X']).ok_or_else(|| format!("Invalid size \"{v}\", use WIDTHxHEIGHT"))?;
                    let w: f32 = w.trim().parse().map_err(|_| format!("Invalid size \"{v}\""))?;
                    let h: f32 = h.trim().parse().map_err(|_| format!("Invalid size \"{v}\""))?;
                    cli.size = Some([w.clamp(200.0, 8000.0), h.clamp(120.0, 8000.0)]);
                }
                "--snapshot" => cli.snapshot = Some(value(&flag)?),
                "--snapshot-delay" => {
                    let v = value(&flag)?;
                    cli.snapshot_delay = Some(v.parse().map_err(|_| format!("Invalid delay \"{v}\""))?);
                }
                "--settings" => cli.settings = true,
                "--settings-tab" => {
                    let v = value(&flag)?;
                    cli.settings_tab = Some(SettingsTab::from_name(&v).ok_or_else(|| format!("Unknown settings tab \"{v}\""))?);
                    cli.settings = true;
                }
                "--background" => cli.background = true,
                "--bg-opacity" => {
                    let v = value(&flag)?;
                    let o: f32 = v.parse().map_err(|_| format!("Invalid opacity \"{v}\""))?;
                    cli.bg_opacity = Some(if o > 1.0 { o / 100.0 } else { o }.clamp(0.0, 1.0));
                }
                "--lan" => cli.lan = true,
                "--on-top" => cli.on_top = Some(true),
                "--no-on-top" => cli.on_top = Some(false),
                "--borderless" => cli.borderless = true,
                "--fullscreen" => cli.fullscreen = true,
                "--list-devices" => cli.list_devices = true,
                "--list-profiles" => cli.list_profiles = true,
                "-h" | "--help" | "/?" => cli.help = true,
                "-V" | "--version" => cli.version = true,
                // macOS passes a process serial number when launched from Finder.
                a if a.starts_with("-psn_") => {}
                other => return Err(format!("Unknown option \"{other}\". Run with --help for usage.")),
            }
        }
        Ok(cli)
    }

    pub fn needs_console(&self) -> bool {
        self.help || self.version || self.list_devices || self.list_profiles
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Cli, String> {
        Cli::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn parses_options() {
        let c = p(&["-c", "side", "--source=test", "--test", "pink", "-m", "scope", "--opacity", "80", "--on-top"]).unwrap();
        assert_eq!(c.profile.as_deref(), Some("side"));
        assert_eq!(c.source, Some(SourceKind::Test));
        assert_eq!(c.test, Some(TestSignal::PinkNoise));
        assert_eq!(c.module, Some(ModuleKind::Oscilloscope));
        assert_eq!(c.opacity, Some(0.8));
        assert_eq!(c.on_top, Some(true));
        assert_eq!(p(&["--style", "console"]).unwrap().style, Some(Skin::Console));
        assert_eq!(p(&["--style", "neon ink"]).unwrap().style, Some(Skin::Neon));
        let c = p(&["--size", "900x500", "--snapshot", "a.png"]).unwrap();
        assert_eq!(c.size, Some([900.0, 500.0]));
        assert_eq!(c.snapshot.as_deref(), Some("a.png"));
    }

    #[test]
    fn module_and_layout_names() {
        assert_eq!(parse_module("spectrogram"), Some(ModuleKind::Spectrogram));
        assert_eq!(parse_module("Spec"), Some(ModuleKind::Spectrum));
        assert_eq!(parse_module("vu"), Some(ModuleKind::Vu));
        assert_eq!(parse_module("history"), Some(ModuleKind::History));
        assert_eq!(parse_layout("quad"), Some(LayoutKind::Quad));
        assert_eq!(parse_layout("single"), Some(LayoutKind::Single));
    }

    #[test]
    fn rejects_unknown() {
        assert!(p(&["--bogus"]).is_err());
        assert!(p(&["--style", "chrome"]).is_err());
        assert!(p(&["--port"]).is_err());
        assert!(p(&["-m", "nothing"]).is_err());
    }
}
