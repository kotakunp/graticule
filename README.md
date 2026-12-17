# Graticule

A real-time audio visualizer in the spirit of MiniMeters, written in Rust. It ships as:

- **A plugin suite (VST3 + CLAP).** One full visualizer, eight single-meter plugins, and an Audio
  Server plugin that streams a track to the standalone app. Audio passes through unchanged unless you
  turn on one of the listening tools.
- **A standalone app.** It meters everything your computer plays (WASAPI loopback on Windows), an
  input device, Audio Server streams from your DAW (on this computer or over the network), or
  built-in test signals.

Both share one interface and one analysis engine (`crates/core`). Settings, presets and themes are
the same everywhere.

## Modules

| Module | Highlights |
| --- | --- |
| **Spectrum** | FFT 1k-32k with multi-resolution mode, 4 window types (Hann, Blackman-Harris, flat top, rectangular), slope tilt, attack/release, fractional-octave smoothing. Styles: line, filled, color map, RTA bars (1/1, 1/3, 1/6, 1/12 octave, semitones), mirrored, radial. Log / linear / mel axis. Peak hold, long-term average, threshold line, peak readout with note name, piano strip. Overlays: stereo width, sidechain, other Graticule instances, masking between main and sidechain. Reference target curves (from a file or a snapshot) with level matching and a difference view, snapshots, reference lines. |
| **Spectrogram** | Horizontal or vertical scrolling, Mid / Side / Mid+Side / L / R, log / linear / mel, adjustable time span, editable color maps. |
| **Waveform** | Scrolling or bar-synced loop mode, multi-band RGB, stacked DJ bands, solid or color-mapped, RMS overlay, linear or dB amplitude, timecode in time or bars and beats. |
| **Oscilloscope** | Free running, zero crossing, pitch tracking (shows a stable cycle of the played note) or beat sync. Persistence, fill, pitch readout, sidechain layer, layers from other instances, scroll to zoom. |
| **Stereometer** | Lissajous, scaled, polar and polar-level views, solid / RGB / multi-band color, correlation and balance meters, per-band correlation, correlation history. |
| **Loudness** | ITU-R BS.1770-4 / EBU R128: momentary, short-term, integrated, loudness range (EBU 3342), true peak (4x oversampled), PSR, PLR, crest factor, distance to target. Peak and RMS bars (fast, slow, custom window), dBFS or K-20 / K-14 / K-12 scales, peak hold, clip lights, pause while the transport is stopped, reset on play. |
| **VU / PPM** | Analog VU plus BBC, EBU, DIN and Nordic PPM ballistics, calibration level, single, LR max, M/S or two-needle stereo. |
| **Tuner** | Chromatic tuner with strobe and pitch history, selectable reference pitch and signal. |
| **Loudness History** | Momentary, short-term and integrated curves over a zoomable time span. |
| **Loudness Report** | Results against streaming platforms (editable list), preview at each platform's playback level, summary text and CSV export. |

Loudness runs on the audio thread, so integrated loudness keeps counting while the plugin window is
closed. Surround inputs up to 7.1 are metered with the BS.1770 channel weights and downmixed for the
displays.

## Features

**Layouts.** Studio, Quad, Horizontal bar, Vertical stack, Grid (any size) and Single meter. Right-click a
module to replace it or change its style; double-click to maximize; pop modules out into their own
windows (native windows in the standalone app).

**Workflow.** Freeze everything (F) or one module (Ctrl+click), hover readouts everywhere, link the
waveform and spectrogram time spans, input trim for the analysis, performance overlay, interface
zoom, keyboard shortcuts for everything (F1 lists them).

**Smooth motion.** The interface renders at your display's refresh rate (in the plugin too, see
`vendor/baseview/VENDORED.md`). Audio arrives in host-sized bursts; Graticule releases it to the
displays evenly in real time, and scrolling views move by fractions of a pixel, so nothing steps or
stutters. Settings > General has a frame rate cap and a "Smooth motion" switch for slow machines.

**Look.** Five style presets: Classic, Phosphor lab (glowing traces, graticule corners, scanlines,
pixel readouts), Neon ink (deep cards, soft glow, geometric type), Analog console (brushed-metal
bezels, cream label plates, LED ladders, seven-segment readouts, a backlit VU) and Editorial (paper,
ink rules, heavy numerals, one accent). Switch them from the toolbar. Presets are only starting
points: Settings > Theme > Customize look sets every part on its own, so you can mix and match:

- panels (flat, CRT screen, floating card, metal bezel, paper sheet) and the backdrop behind them
- module titles (plain, channel LED, accent bar, label plate, numbered, hidden) and their case
- level meters (solid, segmented, LED ladder, glowing cap) with adjustable segment size
- the VU / PPM face (dark, backlit cream, phosphor, neon sweep, paper) and the logo
- four fonts (text, titles, big readouts, small numbers) from 11 bundled typefaces
- glow, white-hot traces, scanlines, LCD readouts, grid strength, panel spacing, motion and hover
  highlights

Styles and color themes are independent. With "Styles and themes switch together" on, picking one
brings its partner along; turn it off to put any style on any colors. Also: a full color editor,
custom color maps with a gradient editor, dimming, and custom instance names and colors. Everything
is saved with presets. Font credits are in `crates/core/assets/fonts/FONTS.md`.

**Capture and files.** A rolling clip buffer of the last N seconds that you can save or drag straight
into your DAW, continuous WAV recording, and offline analysis of an audio file (open it from the
spectrum or report menus, or drop it on the standalone window) that produces a loudness report and
can become a spectrum target. Clip saves and offline analysis run in the background so the
interface stays responsive. Reports can be copied as text or exported as text and CSV. Config files
are written atomically and carry a schema version, so a crash or an upgrade cannot leave a truncated
profile behind.

**Presets.** Save and load named presets, set a default preset for new instances.

**Plugin-only listening tools** (they change the output and are never saved, so a project cannot
open with them on): listen to Mono, Side, Left, Right or swapped channels, Alt+drag on the spectrum
to solo a frequency band, and a monitoring gain to hear the track at a platform's normalized level.

**Instances.** Every Graticule in the same DAW process can see the others: overlay their spectra or
scope traces and compare them by name and color.

**Sidechain.** Feed a second signal to compare spectra, show masking, or overlay it in the
oscilloscope.

**OSC output.** Send loudness, true peak, peak, RMS, correlation and transport state to lighting or
streaming tools. Addresses live under `/graticule` (or `/graticule/<instance>` when an instance
name is set): `/graticule/lufs/momentary`, `/graticule/lufs/short_term`,
`/graticule/lufs/integrated`, `/graticule/lufs/range`, `/graticule/true_peak`,
`/graticule/peak/left`, `/graticule/peak/right`, `/graticule/rms/left`, `/graticule/rms/right`,
`/graticule/correlation`, `/graticule/playing`.

### Standalone app

- Sources: system audio (Windows loopback, follows the default device when you switch outputs),
  any input device, Audio Server streams, or test signals (demo music, 1 kHz at -18 dBFS, log sweep,
  pink noise at -20 dBFS RMS, white noise, out-of-phase and left-only tones). Pick the source from
  the toolbar or in **Settings > App**.
- Meters fall back to silence when the system stops sending audio, instead of freezing on the last
  level.
- Always on top (F10), borderless mode (F9, Alt+drag moves the window and the edges resize it),
  fullscreen (F11), window opacity (Windows) and background-only transparency for overlays and OBS.
- Screenshots (F12) are saved to `Pictures/Graticule` and copied to the clipboard.
- Several windows at once, each with its own profile (Ctrl+N, or `--config <name>`).
- Launch at login (Windows registry, macOS LaunchAgent, Linux autostart entry).
- Window position, size, source and every setting are remembered per profile.

### Plugins in the bundle

| Plugin | Contents |
| --- | --- |
| Graticule | Every module and layout |
| Graticule Spectrum / Spectrogram / Waveform / Oscilloscope / Stereo / Loudness / VU / Tuner | One module each, smaller default window |
| Graticule Audio Server | Streams the track to the standalone app over UDP (default port 47811) |

All of them accept stereo, mono, 5.1 and 7.1, with an optional stereo sidechain.

## Building

Requirements: Rust (stable) and, on Windows, the Visual Studio C++ build tools.

```powershell
# Plugins: target/bundled/Graticule.vst3 and target/bundled/Graticule.clap
cargo xtask bundle graticule --release

# Standalone app: target/release/graticule-app.exe
cargo build -p graticule_app --release

# Tests (loudness reference cases, VU/PPM ballistics, FFT, network streaming, CLI, config,
# recorder, presets, reports, layout and module registry)
cargo test --workspace

# Same checks as CI
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```

GitHub Actions runs formatting, Clippy and the test suite on Windows for every push to `main` and
every pull request (`.github/workflows/ci.yml`).

## Installing the plugins

Copy the bundles into the standard plugin folders (needs an administrator shell on Windows), then
rescan plugins in your DAW:

```powershell
Copy-Item -Recurse -Force target\bundled\Graticule.vst3 "C:\Program Files\Common Files\VST3\"
Copy-Item -Force target\bundled\Graticule.clap "C:\Program Files\Common Files\CLAP\"
```

On macOS use `~/Library/Audio/Plug-Ins/VST3` and `~/Library/Audio/Plug-Ins/CLAP`; on Linux use
`~/.vst3` and `~/.clap`.

## Using the Audio Server

1. Insert **Graticule Audio Server** on a track (or the master bus).
2. In its **Settings > Audio Server** tab, enable **Stream audio** and give the stream a name.
3. In the app, choose **Audio Server** as the source. It follows the newest stream, or pick one by
   name.

For another computer, enable **Accept streams from the network** in the app and enter that
computer's IP address as the destination in the plugin.

## Command line

```text
graticule-app [OPTIONS]

  -c, --config <NAME>     Use a separate configuration profile
  -p, --preset <NAME>     Load a saved preset at startup
  -s, --source <KIND>     system | input | server | test
  -d, --device <NAME>     Capture device (exact name or part of it)
      --test <SIGNAL>     music | sine | sweep | pink | white | phase | left | silence
  -m, --module <NAME>     Show a single module (spectrum, scope, stereo, loudness, vu, ...)
      --popout <NAME>     Open a module in its own window (repeatable)
  -l, --layout <NAME>     studio | quad | horizontal | vertical | grid | single
      --theme <NAME>      Built-in or saved theme (phosphor, neon, console, editorial, ...)
      --style <NAME>      Look preset over the current colors (classic, phosphor, neon,
                          console, editorial)
      --showcase          Every module at once (a 5 x 2 grid)
      --port <PORT>       Audio Server port
      --lan               Accept Audio Server streams from other computers
      --on-top, --no-on-top, --borderless, --fullscreen
      --opacity <0.1-1>   Window opacity (Windows)
      --bg-opacity <0-1>  Background opacity; meters stay solid
      --size <WxH>        Window size, e.g. 900x500
      --settings          Open the settings window on the App tab
      --settings-tab <NAME>  Open the settings window on a tab (theme, spectrum, ...)
      --snapshot <FILE>   Save a PNG of the window after startup, then exit
      --snapshot-delay <SECONDS>
      --background        Open without taking keyboard focus
      --list-devices, --list-profiles, -h/--help, -V/--version
```

Command-line overrides (source, layout, theme, size, ...) apply to the current session only; the
saved profile keeps changes you make in the app, even if the app is running with overrides.

Example: a borderless, always-on-top loudness meter for a second monitor:

```powershell
graticule-app --config lufs --module loudness --borderless --on-top --size 320x480
```

## Files

Everything lives in the user config folder (`%APPDATA%\Graticule` on Windows,
`~/Library/Application Support/Graticule` on macOS, `~/.config/Graticule` on Linux):

- `presets/`: saved presets (JSON)
- `app/<profile>.json`: standalone app profiles
- custom themes and color maps

## Known limitations

- The plugins pass `clap-validator` except for two cases. `param-conversions` crashes inside the
  validator because the plugins expose no automatable parameters (a divide-by-zero in the validator
  itself). `state-invalid-random` aborts because nih-plug's CLAP wrapper trusts the length prefix of
  a saved state. Real hosts don't send random state, and this affects every nih-plug plugin.
- System audio capture is Windows only. On macOS and Linux, choose a loopback device (BlackHole,
  or a PulseAudio / PipeWire monitor) as the input device.
- In-app screenshots capture the main window only, not pop-out windows.
- macOS and Linux builds have not been tested.

## Code layout

- `crates/core`: DSP (FFT, loudness, filters, pitch), analysis, settings, themes, networking, the
  audio tap, test signals, tools (presets, recorder, offline analysis, report, PNG, drag-out) and
  the complete egui interface (`ui/`).
- `crates/plugin`: the nih-plug plugin suite and its editor.
- `crates/app`: the standalone app (audio sources, window features, CLI, profiles).
- `xtask`: the nih-plug bundler.
- `vendor/baseview`: nih-plug's windowing library with display-synced frame pacing on Windows.
- `legacy`: the first single-crate version, kept for reference.

## License

GPL-3.0-or-later. The VST3 bindings used by nih-plug are GPLv3; if you only ship CLAP you can remove
the VST3 export and relicense your own code.
