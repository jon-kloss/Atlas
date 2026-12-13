//! Rules per language (SDD 18.3 step 2): one [`LangResolver`] per language
//! family, registered with [`all`].

use std::collections::BTreeMap;
use std::sync::Arc;

use atlas_core::RepoPath;

use crate::core::LangResolver;

pub mod python;
pub mod rust;
pub mod typescript;

/// The text of manifest files by repository path (`Cargo.toml` for Rust;
/// `package.json`, `tsconfig*.json` and `jsconfig*.json` for TypeScript),
/// read by the caller as plain text. Atlas never runs build tools or
/// project code (SDD 20): the resolvers only read these strings. A file
/// missing from the map is treated as unknown, and each resolver falls back
/// to its language's conventions.
pub type Manifests = BTreeMap<RepoPath, String>;

/// Every language resolver, ready to register:
/// `for r in lang::all(manifests) { registry.register(r); }`.
pub fn all(manifests: Arc<Manifests>) -> Vec<Box<dyn LangResolver>> {
    vec![
        Box::new(rust::RustResolver::new(manifests.clone())),
        Box::new(python::PythonResolver::new(manifests.clone())),
        Box::new(typescript::TsResolver::new(manifests)),
    ]
}
