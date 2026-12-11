//! Shared types for Atlas: ids, node and edge kinds, metrics and errors.
//!
//! This crate must stay free of desktop-only dependencies so it can compile to
//! WebAssembly later (SDD 18.1).

/// The crate version, taken from the workspace package version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_not_empty() {
        assert!(!VERSION.is_empty());
    }
}
