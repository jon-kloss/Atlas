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
pub(super) use unix::Directory;
#[cfg(windows)]
pub(super) use windows::Directory;

const MANIFEST_BYTES: u64 = 64 * 1024;
const QUERY_BYTES: u64 = 8 * 1024;
const CONFIG_BYTES: u64 = 1024 * 1024; // atlas_walk::config::MAX_CONFIG_BYTES

pub(super) fn optional<T>(result: io::Result<T>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(open_error(e)),
    }
}

pub(super) fn open_error(e: io::Error) -> String {
    format!("cannot open ({}), links are not allowed", e.kind())
}

pub(super) fn manifests(dir: &Directory) -> Result<Vec<OsString>, String> {
    let mut names = dir
        .names()
        .map_err(|e| format!("cannot list ({})", e.kind()))?;
    names.retain(|name| Path::new(name).extension() == Some(OsStr::new("toml")));
    names.sort();
    Ok(names)
}

pub(super) fn config(atlas: &Directory) -> Result<Option<String>, String> {
    optional(atlas.file("atlas.toml"))?
        .map(|file| read(file, CONFIG_BYTES))
        .transpose()
}

pub(super) fn query(root: &Directory, file: &str) -> Result<String, String> {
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

pub(super) fn manifest(root: &Directory, file: &str) -> Result<String, String> {
    if invalid_component(file) || file.contains('/') {
        return Err("expected a manifest filename".into());
    }
    read(root.file(file).map_err(open_error)?, MANIFEST_BYTES)
}

fn read(file: File, limit: u64) -> Result<String, String> {
    if !file.metadata().map_err(open_error)?.is_file() {
        return Err("expected a regular adapter file".into());
    }
    let mut data = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("cannot read ({})", e.kind()))?;
    if data.len() as u64 > limit {
        return Err(format!("exceeds {limit} bytes"));
    }
    String::from_utf8(data).map_err(|_| "expected UTF-8".into())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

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
