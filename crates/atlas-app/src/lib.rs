//! The Atlas desktop shell (SDD 18.8): one Tauri 2 window whose surface the
//! Rust renderer owns, with a transparent webview over it for the HTML panels.
//! The map is never drawn inside the webview.
//!
//! Everything that can be decided without a window (argument parsing, the
//! orbit, the scene, the overlay-check report, input forwarding and its
//! measurement) lives in plain modules with unit tests. [`run`] holds the
//! Tauri glue, which needs a display.

mod args;
mod city;
pub mod input;
mod orbit;
mod overlay_check;
mod scene;
mod shell;

pub use args::{Layering, Options, USAGE};
pub use orbit::{ORBIT_PERIOD_SECS, ORBIT_TILT_DEG, orbit_camera};
pub use overlay_check::{FrameCounter, OverlayFacts};
pub use scene::{Scene, demo_scene};
pub use shell::run;
