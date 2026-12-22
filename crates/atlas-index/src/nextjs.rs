//! Detect Next from the owning package, never from a repository-wide
//! dependency, a package name or a generated routes manifest.

use std::collections::{HashMap, HashSet};

use atlas_adapt::nextjs::{FileRoute, files as file_routes};
use atlas_core::{EntryKind, NodeFlags, NodeKind, RepoPath, Result};
use atlas_graph::Store;
use atlas_walk::units::MAX_MANIFEST_BYTES;
use atlas_walk::{FileEntry, Tree};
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

pub(crate) type Routes = HashMap<RepoPath, FileRoute>;

pub(crate) fn eligible(flags: NodeFlags) -> bool {
    !flags.contains(NodeFlags::SYMLINK)
        && !flags.contains(NodeFlags::VIA_LINK)
        && !flags.contains(NodeFlags::GENERATED)
        && !flags.contains(NodeFlags::VENDORED)
        && !flags.contains(NodeFlags::MINIFIED)
}

pub(crate) fn verified_package(bytes: &[u8], hash: &[u8; 32]) -> bool {
    bytes.len() <= MAX_MANIFEST_BYTES
        && blake3::hash(bytes).as_bytes() == hash
        && declares_next(bytes)
}

pub(crate) fn routes(
    tree: &Tree,
    files: &[FileEntry],
    paths: &[RepoPath],
    packages: &HashSet<RepoPath>,
) -> Routes {
    let mut routes = Routes::new();
    if !packages.is_empty() {
        let mut groups = HashMap::<usize, HashMap<&str, &RepoPath>>::new();
        for (i, path) in paths.iter().enumerate() {
            let Some(u) = tree.file_unit[i] else {
                continue;
            };
            let base = &tree.units[u].root;
            if !packages.contains(base) || !eligible(files[i].flags) {
                continue;
            }
            let rel = crate::entries::unit_path(path, Some(&tree.units[u]));
            let root = rel.strip_prefix(b"src/").unwrap_or(rel);
            if (root.starts_with(b"app/") || root.starts_with(b"pages/"))
                && !path.components().any(|part| part == b".next")
                && let Ok(relative) = std::str::from_utf8(rel)
            {
                groups.entry(u).or_default().insert(relative, path);
            }
        }
        for group in groups.into_values() {
            let names: Vec<_> = group.keys().copied().collect();
            for (file, route) in file_routes(&names) {
                routes.insert(group[file].clone(), route);
            }
        }
    }
    routes
}

/// Unchanged files can gain or lose their route after a sibling, unit or
/// package change. On warm open also recover registrations no longer
/// described by the current tree.
pub(crate) fn changed(
    store: &Store,
    paths: &[RepoPath],
    old: Option<&Routes>,
    new: &Routes,
) -> Result<HashSet<usize>> {
    let mut indices = HashSet::new();
    let mut add = |path: &RepoPath| {
        if let Ok(i) = paths.binary_search(path) {
            indices.insert(i);
        }
    };
    for (path, route) in new {
        if old.and_then(|routes| routes.get(path)) != Some(route) {
            add(path);
        }
    }
    if let Some(old) = old {
        for path in old.keys() {
            if !new.contains_key(path) {
                add(path);
            }
        }
    } else {
        store.for_each_node(&[NodeKind::Entry], |n| {
            if matches!(
                n.subkind.entry_kind(n.kind),
                Some(EntryKind::HttpRouteInferredMethod | EntryKind::HttpRouteExportedMethod)
            ) {
                add(&n.path);
            }
        })?;
    }
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_package_bytes_that_changed_since_the_walk() {
        let bytes = br#"{"dependencies":{"next":"16"}}"#;
        assert!(verified_package(bytes, blake3::hash(bytes).as_bytes()));
        assert!(!verified_package(bytes, blake3::hash(b"{}").as_bytes()));
    }

    #[test]
    fn require_an_explicit_package_dependency() {
        for manifest in [
            r#"{"name":"next","scripts":{"start":"next start"}}"#,
            r#"{"dependencies":{"next-auth":"1.0.0"}}"#,
            r#"{"dependencies":{"next":true}}"#,
            r#"{"dependencies":{"next":" "}}"#,
            r#"{"dependencies":{"next":"16"}"#,
        ] {
            assert!(!declares_next(manifest.as_bytes()));
        }
        assert!(declares_next(br#"{"devDependencies":{"next":"^16"}}"#));
    }
}
