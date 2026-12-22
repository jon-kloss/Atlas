//! Shared types for Atlas: ids, node and edge kinds, metrics and errors.
//!
//! This crate must stay free of desktop-only dependencies so it can compile to
//! WebAssembly (SDD 18.1).
//!
//! Every number an enum here stores ends up in SQLite and in lock files. A
//! test pins each one; renumbering is a schema change.

mod macros;

pub mod config;
pub mod edge;
pub mod error;
pub mod failure;
pub mod flags;
pub mod id;
pub mod identity;
pub mod kind;
pub mod lang;
pub mod metric;
pub mod path;
pub mod problem;
pub mod refs;
pub mod text;

pub use config::{IndexConfig, KindOverride, RepoConfig};
pub use edge::{Confidence, EdgeKind};
pub use error::{AtlasError, Result};
pub use flags::NodeFlags;
pub use id::NodeId;
pub use kind::{FileKind, NodeKind, Subkind, SymbolKind};
pub use lang::Lang;
pub use metric::MetricKey;
pub use path::RepoPath;
pub use problem::ProblemKind;
pub use refs::{
    BindingKind, FileRefs, Import, ImportForm, ImportedName, ModuleSpan, RefKind, Reference,
    TypeBinding,
};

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
