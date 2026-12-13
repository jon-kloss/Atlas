//! The resolver (SDD 18.1): turns the references and imports a file names
//! ([`atlas_core::refs`]) into edges with a confidence (SDD 6.2), and imports
//! SCIP indexes.
//!
//! [`core`] is the language-independent resolver and the trait language
//! resolvers implement; [`lang`] and [`scip`] are filled by their own
//! stories.

/// The reference records the resolver reads.
pub use atlas_core::refs;

/// The language-independent part: scopes, imports, name lookup, confidence.
pub mod core;
/// Rules per language.
pub mod lang;
/// SCIP import.
pub mod scip;
