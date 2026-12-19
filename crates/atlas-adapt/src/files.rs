//! Never follow a link supplied by the project, including either component
//! of .atlas/adapters. Check each component before walking into it.

use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::Origin;

pub(super) struct Directory {
    pub root: PathBuf,
    pub manifests: Vec<OsString>,
}

fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT includes directory junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub(super) fn directory(origin: Origin, base: &Path) -> Result<Option<Directory>, String> {
    let mut root = base.to_owned();
    let components: &[&str] = match origin {
        Origin::BuiltIn => &[""],
        Origin::Project => &[".atlas", "adapters"],
    };
    for component in components {
        if !component.is_empty() {
            root.push(component);
        }
        match fs::symlink_metadata(&root) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
            Ok(_) => return Err("expected an adapter directory without links".into()),
            Err(e) if origin == Origin::Project && e.kind() == ErrorKind::NotFound => {
                return Ok(None);
            }
            Err(e) => return Err(format!("cannot inspect adapter directory ({})", e.kind())),
        }
    }

    let mut manifests = Vec::new();
    let entries = fs::read_dir(&root).map_err(|e| format!("cannot list ({})", e.kind()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot list manifest ({})", e.kind()))?;
        if entry.path().extension().is_some_and(|ext| ext == "toml") {
            manifests.push(entry.file_name());
        }
    }
    manifests.sort();
    Ok(Some(Directory { root, manifests }))
}

pub(super) fn query(root: &Path, file: &str) -> Result<String, String> {
    // Apply the same portable spelling on every OS, including rejection
    // of drive-relative paths, UNC names and alternate data streams.
    if file.contains(['\\', ':'])
        || file.chars().any(char::is_control)
        || file.split('/').any(invalid_component)
    {
        return Err("expected a relative query path without . or ..".into());
    }
    if Path::new(file).extension().is_none_or(|ext| ext != "scm") {
        return Err("expected a .scm query file".into());
    }
    read(root, file).map_err(|e| format!("{} {e}", file.escape_default()))
}

fn invalid_component(part: &str) -> bool {
    part.is_empty() || part.ends_with(['.', ' '])
}

pub(super) fn manifest(root: &Path, file: &str) -> Result<String, String> {
    if Path::new(file).file_name() != Some(OsStr::new(file)) {
        return Err("expected a manifest filename".into());
    }
    read(root, file)
}

fn read(root: &Path, file: &str) -> Result<String, String> {
    let mut path = root.to_owned();
    let mut parts = file.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot inspect adapter file ({})", e.kind()))?;
        if is_link(&meta) {
            return Err("links are not allowed in adapter paths".into());
        }
        if parts.peek().is_none() && !meta.is_file() {
            return Err("expected a regular adapter file".into());
        }
    }
    fs::read_to_string(path).map_err(|e| format!("cannot read UTF-8 ({})", e.kind()))
}
