//! Load SDD 5.4 adapters without executing project code. Only the two
//! declarations with defined capture contracts are supported so far.
//! Loading is independent of inspection. Each bad manifest is diagnosed
//! and skipped, leaving other adapters available.

mod catalogue;
mod files;
mod manifest;
mod routes;

pub use catalogue::load;
pub use routes::{Route, RouteSource, builtin_catalogue, builtins, routes};

use atlas_core::Lang;
use tree_sitter::Query;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    BuiltIn,
    Project,
}

/// Manifest names are relative to the adapter directory, configuration
/// paths to the repository. Raw parser messages can quote file contents
/// and must stay out of diagnostics.
#[derive(Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub origin: Origin,
    pub file: String,
    pub message: String,
}

pub struct Adapter {
    pub origin: Origin,
    pub manifest: String,
    pub name: String,
    pub language: Lang,
    pub import: String,
    pub rules: Vec<Rule>,
}

impl Adapter {
    /// Compare with the module as written, e.g. `Import::module`.
    pub fn detects(&self, language: Lang, module: &str) -> bool {
        self.language == language && self.import == module
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declaration {
    HttpRoute,
    SendsToHttpRoute,
}

pub struct Rule {
    pub declaration: Declaration,
    pub file: String,
    pub query: Query,
    /// Exact query text used for compilation and cache invalidation.
    pub source: String,
}

#[derive(Default)]
pub struct Catalogue {
    pub adapters: Vec<Adapter>,
    pub diagnostics: Vec<Diagnostic>,
}
