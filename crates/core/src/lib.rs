//! Shared core of the Graticule plugin suite and standalone app: DSP, analysis, settings and the
//! complete egui interface.

#![allow(clippy::needless_range_loop, clippy::too_many_arguments)]

pub mod analysis;
pub mod dsp;
pub mod net;
pub mod registry;
pub mod settings;
pub mod tap;
pub mod testsignal;
pub mod theme;
pub mod tools;
pub mod ui;
pub mod util;

pub use egui;

/// Locks a mutex even if a previous panic poisoned it; these guards only protect plain data.
pub fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
