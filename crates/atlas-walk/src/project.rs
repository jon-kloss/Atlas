//! Pin the adapter root, then open one child at a time without following
//! links. Check the type and bound the read on the same handle we opened.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::path::Path;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::Directory;
#[cfg(windows)]
pub use windows::Directory;

const MANIFEST_BYTES: u64 = 64 * 1024;
const QUERY_BYTES: u64 = 8 * 1024;

pub fn builtins(root: &Path) -> Result<Directory, String> {
    Directory::open(root).map_err(open_error)
}

pub fn atlas(root: &Path) -> Result<Option<Directory>, String> {
    // A walk can start at one file. Only the selected root gets this
    // exception. A malformed .atlas child still produces a diagnostic.
    let root = match Directory::open(root) {
        Ok(dir) => dir,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(e) => return Err(open_error(e)),
    };
    optional(root.child(".atlas"))
}

pub fn adapters(atlas: &Directory) -> Result<Option<Directory>, String> {
    optional(atlas.child("adapters"))
}

fn optional<T>(result: io::Result<T>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(open_error(e)),
    }
}

fn open_error(e: io::Error) -> String {
    format!("cannot open ({}), links are not allowed", e.kind())
}

fn is_manifest(name: &OsStr) -> bool {
    Path::new(name).extension() == Some(OsStr::new("toml"))
}

pub fn manifests(dir: &Directory) -> Result<Vec<OsString>, String> {
    let mut names = dir
        .names()
        .map_err(|e| format!("cannot list ({})", e.kind()))?;
    names.sort();
    Ok(names)
}

pub(super) fn config_bytes(atlas: &Directory) -> Result<Option<Vec<u8>>, String> {
    optional(atlas.file("atlas.toml"))?
        .map(|file| read_bytes(file, crate::config::MAX_CONFIG_BYTES))
        .transpose()
}

pub fn config(atlas: &Directory) -> Result<Option<String>, String> {
    config_bytes(atlas)?.map(utf8).transpose()
}

pub fn query(root: &Directory, file: &str) -> Result<String, String> {
    if file.split('/').any(invalid_component) {
        return Err("expected a relative query path without . or ..".into());
    }
    if file.split('/').count() > 64 {
        return Err("query path exceeds 64 components".into());
    }
    if Path::new(file).extension().is_none_or(|ext| ext != "scm") {
        return Err("expected a .scm query file".into());
    }

    let mut parts = file.split('/');
    let name = parts.next_back().expect("split always yields a component");
    let open = || {
        let mut parent = None;
        for part in parts {
            parent = Some(parent.as_ref().unwrap_or(root).child(part)?);
        }
        parent.as_ref().unwrap_or(root).file(name)
    };
    let text = open()
        .map_err(open_error)
        .and_then(|f| read(f, QUERY_BYTES))
        .map_err(|e| format!("{} {e}", file.escape_default()))?;

    // Tree-sitter recursively descends groups, alternatives and fields.
    // Bound recursive syntax even for a malformed, unterminated pattern.
    let starts = text.bytes().filter(|&b| matches!(b, b'(' | b'[' | b':'));
    if starts.count() > 256 {
        return Err(format!("{} query is too complex", file.escape_default()));
    }
    Ok(text)
}

fn invalid_component(part: &str) -> bool {
    part.is_empty()
        || part.ends_with(['.', ' '])
        || part.contains(['\\', ':'])
        || part.chars().any(char::is_control)
        || reserved_device(part)
}

// Windows recognises these names even with a suffix such as .scm.
fn reserved_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
}

pub fn manifest(root: &Directory, file: &str) -> Result<String, String> {
    if invalid_component(file) || file.contains('/') {
        return Err("expected a manifest filename".into());
    }
    read(root.file(file).map_err(open_error)?, MANIFEST_BYTES)
}

fn read(file: File, limit: u64) -> Result<String, String> {
    utf8(read_bytes(file, limit)?)
}

fn utf8(data: Vec<u8>) -> Result<String, String> {
    String::from_utf8(data).map_err(|_| "expected UTF-8".into())
}

fn read_bytes(file: File, limit: u64) -> Result<Vec<u8>, String> {
    if !file.metadata().map_err(open_error)?.is_file() {
        return Err("expected a regular file".into());
    }
    let mut data = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("cannot read ({})", e.kind()))?;
    if data.len() as u64 > limit {
        return Err(format!("exceeds {limit} bytes"));
    }
    Ok(data)
}

/// notify's poll backend compares whole seconds. Also check the bounded
/// inputs that can change entries without a source edit. Only read queries
/// that manifests reference, never recurse through the repository.
pub(crate) fn poll_hash(root: &Path) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    let mut add = |input: &[u8]| {
        hash.update(&(input.len() as u64).to_le_bytes());
        hash.update(input);
    };
    if let Ok(Some(atlas)) = atlas(root) {
        match config_bytes(&atlas) {
            Ok(Some(bytes)) => add(&bytes),
            Ok(None) => add(b""),
            Err(_) => add(b"\xff"),
        }
        if let Ok(Some(dir)) = adapters(&atlas)
            && let Ok(names) = manifests(&dir)
        {
            let mut paths = std::collections::BTreeSet::new();
            for name in names {
                let Some(name) = name.to_str() else { continue };
                let Ok(text) = manifest(&dir, name) else {
                    continue;
                };
                add(name.as_bytes());
                add(text.as_bytes());
                let Ok(table) = toml::from_str::<toml::Table>(&text) else {
                    continue;
                };
                for key in ["entry_point", "edge"] {
                    if let Some(rules) = table.get(key).and_then(toml::Value::as_array) {
                        for rule in rules {
                            // Serde also decodes positional declarations.
                            // Both Entry and Edge have query as field two.
                            if let Some(file) = rule
                                .get("query")
                                .or_else(|| rule.get(1))
                                .and_then(toml::Value::as_str)
                            {
                                paths.insert(file.to_owned());
                            }
                        }
                    }
                }
            }
            for path in paths {
                if let Ok(text) = query(&dir, &path) {
                    add(path.as_bytes());
                    add(text.as_bytes());
                }
            }
        }
    }
    hash.finalize()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn polling_includes_named_and_positional_queries_from_both_kinds() {
        let repo = tempdir().unwrap();
        let dir = repo.path().join(".atlas/adapters");
        fs::create_dir_all(&dir).unwrap();
        let query = dir.join("board.scm");
        for rule in [
            "entry_point = [['http_route', 'board.scm']]",
            "edge = [['sends', 'board.scm', 'http_route']]",
            "[[entry_point]]\nkind = 'http_route'\nquery = 'board.scm'",
            "[[edge]]\nkind = 'sends'\nquery = 'board.scm'\nmatch = 'http_route'",
        ] {
            fs::write(dir.join("routes.toml"), rule).unwrap();
            fs::write(&query, "(identifier)").unwrap();
            let before = poll_hash(repo.path());
            fs::write(&query, "(expression)").unwrap();
            assert_ne!(before, poll_hash(repo.path()), "{rule}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn replacements_after_discovery_cannot_redirect_reads() {
        use std::os::unix::fs::symlink;

        let repo = tempdir().unwrap();
        let outside = tempdir().unwrap();
        let path = repo.path().join("adapters");
        let moved = repo.path().join("moved");
        fs::create_dir_all(path.join("queries")).unwrap();
        fs::write(path.join("board.toml"), "inside").unwrap();
        fs::write(path.join("queries/get.scm"), "inside").unwrap();
        fs::create_dir(outside.path().join("queries")).unwrap();
        fs::write(outside.path().join("board.toml"), "outside").unwrap();
        fs::write(outside.path().join("queries/get.scm"), "outside").unwrap();

        let dir = Directory::open(&path).unwrap();
        assert_eq!(manifests(&dir).unwrap(), [OsString::from("board.toml")]);
        fs::rename(&path, &moved).unwrap();
        symlink(outside.path(), &path).unwrap();
        assert_eq!(manifest(&dir, "board.toml").unwrap(), "inside");
        assert_eq!(query(&dir, "queries/get.scm").unwrap(), "inside");

        // Swap a leaf after opening it, and a nested directory before
        // opening it. No second path lookup may read the outside bytes.
        let held = dir.file("board.toml").unwrap();
        let leaf = moved.join("board.toml");
        fs::remove_file(&leaf).unwrap();
        symlink(outside.path().join("board.toml"), &leaf).unwrap();
        assert_eq!(read(held, MANIFEST_BYTES).unwrap(), "inside");
        assert!(manifest(&dir, "board.toml").is_err());
        let nested = moved.join("queries");
        fs::rename(&nested, moved.join("old")).unwrap();
        symlink(outside.path().join("queries"), nested).unwrap();
        assert!(query(&dir, "queries/get.scm").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn parents_and_leaf_cannot_be_replaced_while_open() {
        let repo = tempdir().unwrap();
        let path = repo.path().join("adapters");
        fs::create_dir_all(path.join("queries")).unwrap();
        let leaf = path.join("queries/get.scm");
        fs::write(&leaf, "inside").unwrap();
        let dir = Directory::open(&path).unwrap().child("queries").unwrap();
        let file = dir.file("get.scm").unwrap();
        assert!(fs::rename(&path, repo.path().join("moved")).is_err());
        assert!(fs::rename(&leaf, path.join("old.scm")).is_err());
        assert_eq!(read(file, QUERY_BYTES).unwrap(), "inside");
        drop(dir);
        fs::rename(&path, repo.path().join("moved")).unwrap();
    }
}
