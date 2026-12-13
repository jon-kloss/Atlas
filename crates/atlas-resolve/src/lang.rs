//! Rules per language. Each language resolver adds one line to [`all`].

use std::collections::BTreeMap;
use std::sync::Arc;

use atlas_core::RepoPath;

use crate::core::LangResolver;

/// The text of the repository's manifest files by path: every
/// `Cargo.toml` (a virtual workspace at the root included), `package.json`
/// and `pyproject.toml` the index holds, read as text only. Filled by the
/// caller (`atlas-index`); nothing here reads files.
pub type Manifests = BTreeMap<RepoPath, String>;

/// Every language resolver this crate has, in registration order, given
/// the repository's manifests. The resolve stage of the index registers
/// exactly these; with none, only the language-neutral steps run.
pub fn all(manifests: Arc<Manifests>) -> Vec<Box<dyn LangResolver>> {
    let _ = manifests;
    Vec::new()
}
