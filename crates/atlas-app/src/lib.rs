//! The Atlas desktop shell (SDD 18.8): one Tauri 2 window whose surface the
//! Rust renderer owns, with a transparent webview over it for the HTML panels.
//! The map is never drawn inside the webview.
//!
//! Everything that can be decided without a window (argument parsing, the
//! orbit, the overlay-check report, input forwarding and its
//! measurement) lives in plain modules with unit tests. [`run`] holds the
//! Tauri glue, which needs a display.
//!
//! [`run_webmap`] is a separate M0 measurement mode (#16, decision 0016): the
//! renderer compiled to WebAssembly drawing inside the webview. It runs only
//! with `--webmap` or `--bench webmap-frame` and changes nothing in [`run`].

pub mod api;
mod args;
mod bench;
mod drag_drop;
pub mod editor;
pub mod files;
pub mod input;
mod input_plugin;
pub mod insets;
mod layout;
mod layout_report;
mod native_input;
pub mod nav;
mod orbit;
mod overlay_check;
mod pagewatch;
pub mod recent;
pub mod repo;
mod selftest;
pub mod session;
mod shell;
mod surface_thread;
mod theme;
mod webmap;
mod webui;

pub use args::{BenchKind, Layering, Options, USAGE};
pub use bench::BenchArgs;
pub use layout::{
    DockedRects, LAYOUT_ENV, LayoutChoice, LayoutMode, LayoutReason, LayoutSetting, PlatformFacts,
    PxRect, SelfTestOutcome, decide, docked_rects,
};
pub use native_input::{MapController, MapInput};
pub use orbit::{ORBIT_PERIOD_SECS, ORBIT_TILT_DEG, orbit_camera};
pub use overlay_check::{FrameCounter, OverlayFacts};
pub use selftest::{
    Capture, CaptureError, MAP_COLOUR, PATCH_COLOUR, PATCH_CSS_PX, PixelLayout, Reading, classify,
    to_rgba,
};
pub use shell::{DEMO_BUILDINGS, run};
pub use theme::{THEME_ENV, parse_theme, resolve_theme};
pub use webmap::{USAGE as WEBMAP_USAGE, WebmapOptions, allow_wasm, run as run_webmap};

/// The app context. `generate_context!` may expand only once per crate: on
/// macOS it defines the embedded Info.plist symbol, so the shell and the web
/// map mode share this one.
pub(crate) fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}
