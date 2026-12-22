//! Editor rows as data and launch templates (SDD 13.2).
//!
//! Atlas never runs the code it analyses and never builds a shell command
//! line: commands are argument lists handed straight to the operating system.

mod detect;
mod error;
mod launch;
mod row;
mod settings;
mod template;

pub use detect::{detected, program_path};
pub use error::BridgeError;
pub use launch::{Launcher, RecordingLauncher, SystemLauncher};
pub use row::{
    Detect, EditorRow, Installation, LaunchTemplate, RowStatus, builtin_rows, parse_rows, row,
};
pub use settings::{Preferences, check_arguments, custom_editor};
pub use template::{Launch, Target, render};
