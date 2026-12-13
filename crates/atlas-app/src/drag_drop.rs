//! What a drop on the window does (#137, SDD 17.3). The rule is a pure
//! function over what the paths are, so it is tested without a window.
//! Tauri hands the paths to Rust only: the page never sees one.
//!
//! - Exactly one path that is a folder: open it.
//! - Exactly one path that is a file: open the folder it is in.
//! - Several paths, or one that is neither: refused with a notice.
//!
//! Whether a drop is taken at all (no repository open, or an empty one) is
//! the session's rule ([`crate::session::Session::accepts_open`]).

use std::path::{Path, PathBuf};

use atlas_api::DropNotice;

/// What a dropped path is, as the file system says (links followed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    Folder,
    File,
    /// Missing, or something else (a device, a socket).
    Other,
}

/// What to do with a drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropDecision {
    Open(PathBuf),
    Refuse(DropNotice),
}

/// The kind of `path` on disk.
pub fn path_kind(path: &Path) -> PathKind {
    match std::fs::metadata(path) {
        Ok(m) if m.is_dir() => PathKind::Folder,
        Ok(m) if m.is_file() => PathKind::File,
        _ => PathKind::Other,
    }
}

/// Decides a drop of `paths`; `kind` says what each path is.
pub fn decide_drop(paths: &[PathBuf], kind: impl Fn(&Path) -> PathKind) -> DropDecision {
    let [path] = paths else {
        return DropDecision::Refuse(if paths.is_empty() {
            DropNotice::NotAFolder
        } else {
            DropNotice::Several
        });
    };
    match kind(path) {
        PathKind::Folder => DropDecision::Open(path.clone()),
        PathKind::File => match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => {
                DropDecision::Open(parent.to_path_buf())
            }
            _ => DropDecision::Refuse(DropNotice::NotAFolder),
        },
        PathKind::Other => DropDecision::Refuse(DropNotice::NotAFolder),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(p: &Path) -> PathKind {
        match p.to_str().unwrap() {
            s if s.ends_with("/dir") => PathKind::Folder,
            s if s.ends_with(".rs") => PathKind::File,
            _ => PathKind::Other,
        }
    }

    fn decide(paths: &[&str]) -> DropDecision {
        let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        decide_drop(&paths, kind)
    }

    #[test]
    fn one_folder_opens() {
        assert_eq!(
            decide(&["/w/dir"]),
            DropDecision::Open(PathBuf::from("/w/dir"))
        );
    }

    #[test]
    fn one_file_opens_its_folder() {
        assert_eq!(
            decide(&["/w/proj/main.rs"]),
            DropDecision::Open(PathBuf::from("/w/proj"))
        );
    }

    #[test]
    fn several_things_are_refused_even_when_each_would_open() {
        assert_eq!(
            decide(&["/w/dir", "/x/dir"]),
            DropDecision::Refuse(DropNotice::Several)
        );
        assert_eq!(
            decide(&["/w/a.rs", "/w/b.rs", "/w/c.rs"]),
            DropDecision::Refuse(DropNotice::Several)
        );
    }

    #[test]
    fn nothing_or_something_else_is_refused() {
        assert_eq!(decide(&[]), DropDecision::Refuse(DropNotice::NotAFolder));
        assert_eq!(
            decide(&["/dev/null"]),
            DropDecision::Refuse(DropNotice::NotAFolder)
        );
        // A file with no folder to speak of.
        assert_eq!(
            decide(&["lonely.rs"]),
            DropDecision::Refuse(DropNotice::NotAFolder)
        );
    }

    #[test]
    fn kinds_come_from_the_file_system() {
        let dir = std::env::temp_dir();
        assert_eq!(path_kind(&dir), PathKind::Folder);
        let file = std::env::temp_dir().join(format!("atlas-drop-{}.txt", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(path_kind(&file), PathKind::File);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(path_kind(&file), PathKind::Other);
    }
}
