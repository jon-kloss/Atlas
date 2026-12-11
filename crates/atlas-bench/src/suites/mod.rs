//! Registered suites. Add one module and one line in [`all`].

use crate::Suite;

pub mod frame;
pub mod index;
pub mod selftest;

/// Every registered suite.
pub fn all() -> Vec<&'static dyn Suite> {
    vec![
        &frame::Frame,
        &index::Index,
        &selftest::SelfTest,
        // New suites: add one line here, e.g. `&frame::Frame,`.
    ]
}

/// Looks a suite up by name.
pub fn find(name: &str) -> Option<&'static dyn Suite> {
    all().into_iter().find(|s| s.name() == name)
}
