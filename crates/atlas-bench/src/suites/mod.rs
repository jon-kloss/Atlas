//! Registered suites. Add one module and one line in [`all`].

use crate::Suite;

pub mod index;
pub mod input;
pub mod selftest;

/// Every registered suite.
pub fn all() -> Vec<&'static dyn Suite> {
    vec![
        &index::Index,
        &input::Input,
        &selftest::SelfTest,
        // New suites: add one line here, e.g. `&frame::Frame,`.
    ]
}

/// Looks a suite up by name.
pub fn find(name: &str) -> Option<&'static dyn Suite> {
    all().into_iter().find(|s| s.name() == name)
}
