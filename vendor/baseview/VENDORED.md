# Vendored baseview

Copy of [baseview](https://github.com/RustAudio/baseview) at rev `9a0b42c09d712777b2edb4c5e0cb6baf21e988f0`
(the revision nih-plug uses), wired in through `[patch]` in the workspace `Cargo.toml`.
License: MIT OR Apache-2.0 (see the LICENSE files).

## Changes

- `src/win/window.rs`: plugin windows used a 15 ms `SetTimer` to drive `on_frame`. Windows only
  fires timers on its ~15.6 ms system tick, so the editor rendered at about 64 fps with irregular
  skipped frames, which shows up as stutter on high refresh displays. A small thread now waits on
  `DwmFlush` (returns after every compositor frame) and posts one frame message per refresh, with
  at most one in flight. The old timer is still used if the thread can't be started.
- `Cargo.toml`: added the `dwmapi` winapi feature; removed the examples and dev-dependencies.
