//! The Atlas desktop shell (SDD 18.8): one Tauri 2 window whose surface the
//! Rust renderer owns, with a transparent webview over it for the HTML panels.
//! The map is never drawn inside the webview.
//!
//! Everything that can be decided without a window (argument parsing, the
//! orbit, the scene, the overlay-check report) lives in plain modules with
//! unit tests. [`run`] holds the Tauri glue, which needs a display.
//!
//! [`run_webmap`] is a separate M0 measurement mode (#16, decision 0016): the
//! renderer compiled to WebAssembly drawing inside the webview. It runs only
//! with `--webmap` or `--bench webmap-frame` and changes nothing in [`run`].

mod args;
mod orbit;
mod overlay_check;
mod scene;
mod shell;
mod webmap;

pub use args::{Layering, Options, USAGE};
pub use orbit::{ORBIT_PERIOD_SECS, ORBIT_TILT_DEG, orbit_camera};
pub use overlay_check::{FrameCounter, OverlayFacts};
pub use scene::{Scene, demo_scene};
pub use shell::run;
pub use webmap::{USAGE as WEBMAP_USAGE, WebmapOptions, allow_wasm, run as run_webmap};

/// The app context. `generate_context!` may expand only once per crate: on
/// macOS it defines the embedded Info.plist symbol, so the shell and the web
/// map mode share this one.
pub(crate) fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}
