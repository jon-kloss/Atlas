//! Registered suites. Add one module and one line in [`all`].

use crate::Suite;

pub mod accuracy;
pub mod app_timing;
pub mod blast_radius;
pub mod frame;
pub mod index;
pub mod index_links;
pub mod input;
pub mod layout_determinism;
pub mod layout_replay;
pub mod links_determinism;
pub mod selftest;
pub mod webmap;

/// Every registered suite.
pub fn all() -> Vec<&'static dyn Suite> {
    vec![
        &accuracy::Accuracy,
        &blast_radius::BlastRadius,
        &frame::Frame,
        &index::Index,
        &index_links::IndexLinks,
        &input::Input,
        &layout_determinism::LayoutDeterminism,
        &layout_replay::LayoutReplay,
        &links_determinism::LinksDeterminism,
        &selftest::SelfTest,
        // New suites: add one line here, e.g. `&input::Input,`.
    ]
}

/// Looks a suite up by name.
pub fn find(name: &str) -> Option<&'static dyn Suite> {
    all().into_iter().find(|s| s.name() == name)
}
