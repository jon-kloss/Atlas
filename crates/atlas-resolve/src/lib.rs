//! The resolver (SDD 18.1): turns the references and imports a file names
//! ([`atlas_core::refs`]) into edges with a confidence (SDD 6.2), and imports
//! SCIP indexes.
//!
//! Empty for now: the modules below are filled by their own stories, so they
//! can add files without each creating the crate.

/// The reference records the resolver reads.
pub use atlas_core::refs;

/// The language-independent part: scopes, imports, name lookup, confidence.
pub mod core;
/// Rules per language.
pub mod lang;
/// SCIP import.
pub mod scip;
