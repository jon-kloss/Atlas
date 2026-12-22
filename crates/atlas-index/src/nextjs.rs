//! Detect Next from the owning package, never from a repository-wide
//! dependency, a package name or a generated routes manifest.

use std::collections::HashSet;

use atlas_core::RepoPath;
use atlas_walk::{ManifestKind, Tree, units::MAX_MANIFEST_BYTES};
use serde_json::Value;

fn declares_next(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let Ok(package) = serde_json::from_slice::<Value>(bytes) else {
        return false;
    };
    ["dependencies", "devDependencies", "optionalDependencies"]
        .iter()
        .any(|&section| {
            package[section]["next"]
                .as_str()
                .is_some_and(|version| !version.trim().is_empty())
        })
}

/// Indices into this walk's `Tree::units`, for lookup via `Tree::file_unit`.
pub(crate) fn packages(tree: &Tree, read: &dyn Fn(&RepoPath) -> Option<Vec<u8>>) -> HashSet<usize> {
    let mut found = HashSet::new();
    for (i, unit) in tree.units.iter().enumerate() {
        if unit.manifest == ManifestKind::PackageJson
            && let Ok(path) = unit.root.join(b"package.json")
            && let Some(bytes) = read(&path)
            && bytes.len() <= MAX_MANIFEST_BYTES
            && declares_next(&bytes)
        {
            found.insert(i);
        }
    }
    found
}
