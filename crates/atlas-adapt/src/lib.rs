//! Load SDD 5.4 adapters without executing project code. Only the two
//! declarations with defined capture contracts are supported so far.
//! Loading is independent of inspection. Each bad manifest is diagnosed
//! and skipped, leaving other adapters available.

mod files;
mod manifest;
pub mod resource;
mod routes;

pub use routes::{Route, RouteSource, builtins, routes};

use std::collections::BTreeMap;
use std::path::Path;

use atlas_core::Lang;
use tree_sitter::Query;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    BuiltIn,
    Project,
}

/// Paths in diagnostics are relative to the adapter directory. Never
/// include raw parser messages, which can quote arbitrary file contents.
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
}

#[derive(Default)]
pub struct Catalogue {
    pub adapters: Vec<Adapter>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Read top-level TOML manifests from the built-in adapter directory and
/// the repository's `.atlas/adapters/`. Either source can be omitted.
/// Adapters are ordered by language and name. Entry points precede edges,
/// in declaration order within each list.
pub fn load(built_in: Option<&Path>, repository: Option<&Path>) -> Catalogue {
    let mut result = Catalogue::default();
    if let Some(root) = built_in {
        result.scan(Origin::BuiltIn, root);
    }
    if let Some(root) = repository {
        result.scan(Origin::Project, root);
    }

    // There is no override policy. Keep every conflicting source visible
    // in diagnostics and never silently choose a winner.
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for adapter in result.adapters.drain(..) {
        let key = (adapter.language, adapter.name.clone());
        groups.entry(key).or_default().push(adapter);
    }
    for group in groups.into_values() {
        if group.len() == 1 {
            result.adapters.extend(group);
        } else {
            for adapter in group {
                result.diagnostics.push(Diagnostic {
                    origin: adapter.origin,
                    file: adapter.manifest.escape_default().to_string(),
                    message: "duplicate adapter name and language, resolve conflict".into(),
                });
            }
        }
    }
    result
}

impl Catalogue {
    fn scan(&mut self, origin: Origin, root: &Path) {
        let directory = match files::directory(origin, root) {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(message) => {
                self.diagnostics.push(Diagnostic {
                    origin,
                    file: ".".into(),
                    message,
                });
                return;
            }
        };
        for name in directory.manifests {
            let Some(file) = name.to_str() else {
                self.diagnostics.push(Diagnostic {
                    origin,
                    file: name.as_encoded_bytes().escape_ascii().to_string(),
                    message: "expected a UTF-8 manifest filename".into(),
                });
                continue;
            };
            match manifest::load(origin, &directory.root, file) {
                Ok(adapter) => self.adapters.push(adapter),
                Err(message) => self.diagnostics.push(Diagnostic {
                    origin,
                    file: file.escape_default().to_string(),
                    message,
                }),
            }
        }
    }
}
