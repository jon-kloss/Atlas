//! The typed content of `.atlas/atlas.toml` (SDD 15.1, 17.5).
//!
//! Plain data, no I/O: the reader lives in `atlas-walk`. Unknown tables and
//! keys are accepted (other stories and milestones add sections), so these
//! types never use `deny_unknown_fields`.

use serde::{Deserialize, Serialize};

use crate::kind::FileKind;

/// Repository settings read from `.atlas/atlas.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoConfig {
    /// A stable repository id chosen by the user (SDD 5.1).
    #[serde(default)]
    pub id: Option<String>,
    /// `[index]`: what the walk lists and parses.
    #[serde(default)]
    pub index: IndexConfig,
    /// `[[kind]]`: kind-of-file overrides (SDD 4.1 rule 1), in file order.
    #[serde(default, rename = "kind")]
    pub kinds: Vec<KindOverride>,
    /// `[teams]`: team name to the people in it (SDD 9, Owners lens). A
    /// member is a CODEOWNERS handle, an author name or an e-mail address.
    #[serde(default)]
    pub teams: std::collections::BTreeMap<String, Vec<String>>,
}

/// `[index]` table (SDD 17.5).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexConfig {
    /// Gitignore-syntax patterns, relative to the repository root, applied
    /// on top of `.gitignore`.
    #[serde(default)]
    pub ignore: Vec<String>,
    /// Largest file to parse, in bytes (default 2 MB).
    #[serde(default)]
    pub max_parse_bytes: Option<u64>,
    /// File count above which indexing becomes on demand (default 200,000).
    #[serde(default)]
    pub on_demand_files: Option<u64>,
}

/// One `[[kind]]` table: files matching `path` get `kind`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KindOverride {
    /// Glob, gitignore syntax, relative to the repository root.
    pub path: String,
    /// Lower-case kind name, for example `test` or `generated`.
    pub kind: FileKind,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_empty() {
        let c = RepoConfig::default();
        assert!(c.id.is_none() && c.kinds.is_empty() && c.index.ignore.is_empty());
    }
}
