//! The SQLite graph store (SDD 18.4): one database file per repository in the
//! OS cache folder, with a typed, batched API to write and read nodes,
//! metrics, aliases and meta values.
//!
//! Node ids go to SQLite as `i64` bit casts ([`atlas_core::NodeId::as_i64`]),
//! so an id above `i64::MAX` is negative in SQL: never order or range-query
//! by id and expect numeric meaning. Every "ordered by id" read uses the
//! signed SQL order, which differs from `NodeId`'s unsigned order for ids
//! of 2^63 and above.
//!
//! The text index of decision 0029 (a contentless FTS5 table keyed by node
//! id) is not created here; it has its own story. Every row that describes
//! code carries its node id and content hash so it can be filled later.

pub mod blobcache;
pub mod memory;
pub mod query;
pub mod read;
pub mod schema;
pub mod search;
pub mod store;
pub mod synth;
pub mod write;

#[cfg(not(target_arch = "wasm32"))]
pub mod location;

#[cfg(not(target_arch = "wasm32"))]
pub mod session;

pub use memory::{Graph, GraphChange, Ix, Load};
pub use read::{Counts, KnownFile, ProblemRow};
pub use store::Store;
pub use write::{EdgeRow, NodeRow, WriteTx};

pub(crate) fn db_err(e: rusqlite::Error) -> atlas_core::AtlasError {
    atlas_core::AtlasError::Store(e.to_string())
}
