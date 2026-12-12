//! From a node id to a file on disk, safely (SDD 20: "Symlinks: Not
//! followed outside the repository root"). The page never sends a path: the
//! path comes from the graph, is joined to the root, resolved by the file
//! system, and refused unless it is still inside the root and a regular
//! file.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use atlas_api::{ApiError, ErrorCode};

use crate::api::{FileEntry, NodePaths};

/// A file of the repository, resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// The file as the file system resolves it (symbolic links followed).
    pub path: PathBuf,
    /// The repository root, resolved the same way.
    pub root: PathBuf,
    pub entry: FileEntry,
}

fn not_found(m: &str) -> ApiError {
    ApiError::new(ErrorCode::NotFound, m)
}

/// The canonical form of `p`, with errors as the API names them.
pub fn canonical(p: &Path) -> Result<PathBuf, ApiError> {
    p.canonicalize().map_err(|e| match e.kind() {
        ErrorKind::NotFound => not_found("the file is not on disk"),
        _ => ApiError::new(ErrorCode::Internal, format!("cannot resolve the file: {e}")),
    })
}

/// The file `node` names, refused when it resolves outside the root or is
/// not a regular file.
pub fn resolve(paths: &dyn NodePaths, node: atlas_core::NodeId) -> Result<Resolved, ApiError> {
    let entry = paths
        .file(node)
        .ok_or_else(|| not_found("not a file of this repository"))?;
    resolve_entry(entry)
}

/// As [`resolve`], for an entry already looked up.
pub fn resolve_entry(entry: FileEntry) -> Result<Resolved, ApiError> {
    let root = canonical(&entry.root)?;
    let path = canonical(&entry.path)?;
    check_inside(&root, &path)?;
    let meta = std::fs::metadata(&path)
        .map_err(|e| ApiError::new(ErrorCode::Internal, format!("cannot read the file: {e}")))?;
    if !meta.is_file() {
        return Err(ApiError::new(ErrorCode::Refused, "not a regular file"));
    }
    Ok(Resolved { path, root, entry })
}

/// Refuses `path` unless it is inside `root`. Both are canonical, so the
/// comparison is by what the file system resolved, component by component.
pub fn check_inside(root: &Path, path: &Path) -> Result<(), ApiError> {
    if path.starts_with(root) && path != root {
        Ok(())
    } else {
        Err(ApiError::new(
            ErrorCode::Refused,
            "the file resolves outside the repository",
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Node ids to repository-relative paths, for tests.
    #[derive(Default)]
    pub struct FakePaths {
        pub root: PathBuf,
        pub files: Mutex<HashMap<u64, String>>,
    }

    impl FakePaths {
        pub fn new(root: &Path, files: &[(u64, &str)]) -> Self {
            FakePaths {
                root: root.to_path_buf(),
                files: Mutex::new(files.iter().map(|(i, p)| (*i, (*p).to_owned())).collect()),
            }
        }
    }

    impl NodePaths for FakePaths {
        fn file(&self, node: atlas_core::NodeId) -> Option<FileEntry> {
            let files = self.files.lock().unwrap();
            let rel = files.get(&node.0)?;
            Some(FileEntry {
                path: self.root.join(rel),
                root: self.root.clone(),
                name: rel.rsplit('/').next().unwrap_or(rel).to_owned(),
                asset: rel.ends_with(".png"),
            })
        }
    }

    fn id(n: u64) -> atlas_core::NodeId {
        atlas_core::NodeId(n)
    }

    #[test]
    fn resolves_a_file_and_refuses_the_rest() {
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "s").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = &dir.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(dir.path().join("escape.rs"), "").unwrap();
        std::fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
        std::fs::write(root.join("b.rs"), "").unwrap();
        let paths = FakePaths::new(
            root,
            &[
                (1, "src/a.rs"),
                (2, "src"),
                (3, "gone.rs"),
                (4, "src/../../escape.rs"),
                (5, "link-out.txt"),
                (6, "link-in.rs"),
                (7, "src/../b.rs"),
            ],
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("secret.txt"),
                root.join("link-out.txt"),
            )
            .unwrap();
            std::os::unix::fs::symlink(root.join("src/a.rs"), root.join("link-in.rs")).unwrap();
        }

        let r = resolve(&paths, id(1)).unwrap();
        assert!(r.path.ends_with("src/a.rs"));
        assert_eq!(r.root, root.canonicalize().unwrap());
        assert_eq!(resolve(&paths, id(2)).unwrap_err().code, ErrorCode::Refused);
        assert_eq!(
            resolve(&paths, id(3)).unwrap_err().code,
            ErrorCode::NotFound
        );
        assert_eq!(resolve(&paths, id(4)).unwrap_err().code, ErrorCode::Refused);
        assert_eq!(
            resolve(&paths, id(99)).unwrap_err().code,
            ErrorCode::NotFound
        );
        // `..` that stays inside the root is fine.
        assert!(resolve(&paths, id(7)).unwrap().path.ends_with("b.rs"));
        #[cfg(unix)]
        {
            assert_eq!(resolve(&paths, id(5)).unwrap_err().code, ErrorCode::Refused);
            let r = resolve(&paths, id(6)).unwrap();
            assert!(
                r.path.ends_with("src/a.rs"),
                "a link inside the root is followed"
            );
        }
    }
}
