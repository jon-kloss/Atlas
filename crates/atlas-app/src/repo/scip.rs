//! A SCIP index file for the open repository (#457, SDD 18.3, open
//! question Q28): given with `--scip <file>` or the `use_scip_index`
//! command, remembered per repository in its cache folder (never in the
//! repository), and handed to the live index, which reads it in the
//! background (`atlas_index::SessionOptions::scip`).
//!
//! The app opens one repository at a time, so two process-wide slots carry
//! what the shell's lane does not: the path asked for, until the next live
//! index of that repository starts ([`request`], [`for_open`]), and the
//! status of the index in use, which the driver writes before it publishes
//! the connections and the session reads when it mirrors them
//! ([`publish`], [`status`]).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use atlas_api::{ApiError, ErrorCode, ScipPhase, ScipStatus};
use atlas_index::ScipReport;

/// The file beside the index that holds the remembered path, as UTF-8 or
/// as the path's bytes on Unix.
pub const REMEMBERED: &str = "scip-path";

/// A path asked for: for the repository at `root` (the flag), or for the
/// next one that starts (the command, which acts on the open repository).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    root: Option<PathBuf>,
    /// `None` forgets the remembered path.
    path: Option<PathBuf>,
}

static REQUEST: Mutex<Option<Request>> = Mutex::new(None);
static STATUS: Mutex<Option<ScipStatus>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Checks a SCIP index path as the user gave it: an existing file. The
/// path is made absolute so a later open from elsewhere finds it.
pub fn check_file(path: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("cannot read the SCIP index {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("the SCIP index {} is not a file", path.display()));
    }
    path.canonicalize()
        .map_err(|e| format!("cannot read the SCIP index {}: {e}", path.display()))
}

/// Asks the next live index of `root` (any repository when `None`) to use
/// `path`, or to forget the remembered one.
pub fn request(root: Option<PathBuf>, path: Option<PathBuf>) {
    *lock(&REQUEST) = Some(Request { root, path });
}

/// Drops a request no open will take (the command failed).
pub fn cancel_request() {
    *lock(&REQUEST) = None;
}

/// The repository closes: a request of the command, which was for it, is
/// dropped so that the next repository never takes it. A request of the
/// flag names its repository and stays.
pub fn repository_closed() {
    let mut slot = lock(&REQUEST);
    if slot.as_ref().is_some_and(|r| r.root.is_none()) {
        *slot = None;
    }
}

/// The remembered path's file for `root`, in its cache folder.
fn remembered_file(cache_root: &Path, root: &Path) -> atlas_core::Result<PathBuf> {
    Ok(atlas_graph::location::repo_dir_for(cache_root, root)?.join(REMEMBERED))
}

/// The SCIP index remembered for `root`, if any.
pub fn remembered(cache_root: &Path, root: &Path) -> Option<PathBuf> {
    let bytes = std::fs::read(remembered_file(cache_root, root).ok()?).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(path_from_bytes(bytes))
}

/// Remembers `path` for `root`, or forgets it.
pub fn remember(cache_root: &Path, root: &Path, path: Option<&Path>) -> atlas_core::Result<()> {
    let file = remembered_file(cache_root, root)?;
    match path {
        Some(p) => {
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| atlas_core::AtlasError::io_at(dir, &e))?;
            }
            std::fs::write(&file, path_bytes(p))
                .map_err(|e| atlas_core::AtlasError::io_at(&file, &e))
        }
        None => match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(atlas_core::AtlasError::io_at(&file, &e)),
        },
    }
}

#[cfg(unix)]
fn path_bytes(p: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    p.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_bytes(p: &Path) -> Vec<u8> {
    p.to_string_lossy().into_owned().into_bytes()
}

#[cfg(unix)]
fn path_from_bytes(b: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(b))
}

#[cfg(not(unix))]
fn path_from_bytes(b: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&b).into_owned())
}

/// The SCIP index the live index of the canonical `root` opens with: a
/// request for it is remembered (or the remembered path forgotten) first.
/// A path that cannot be remembered is still used for this open.
pub fn for_open(cache_root: &Path, root: &Path) -> Option<PathBuf> {
    let asked = {
        let mut slot = lock(&REQUEST);
        match slot.as_ref() {
            Some(r) if r.root.as_deref().is_none_or(|x| x == root) => slot.take(),
            _ => None,
        }
    };
    if let Some(r) = asked
        && let Err(e) = remember(cache_root, root, r.path.as_deref())
    {
        eprintln!("atlas-app: cannot remember the SCIP index: {e}");
        return r.path;
    }
    remembered(cache_root, root)
}

/// The status of the SCIP index in use, for the interface.
pub fn status_of(report: &ScipReport) -> ScipStatus {
    let file = report
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let n = |x: u64| u32::try_from(x).unwrap_or(u32::MAX);
    let s = report.summary.as_ref();
    let phase = if report.refused.is_some() {
        ScipPhase::Refused
    } else if report.dropped {
        ScipPhase::Dropped
    } else if report.done {
        ScipPhase::Used
    } else if s.is_some() {
        ScipPhase::Importing
    } else {
        ScipPhase::Reading
    };
    ScipStatus {
        phase,
        file,
        documents: s.map_or(0, |s| n(s.documents)),
        used: s.map_or(0, |s| n(s.used)),
        empty: s.map_or(0, |s| n(s.empty)),
        stale: s.map_or(0, |s| n(s.stale)),
        reason: report.refused.clone(),
        replaced: n(report.replaced),
    }
}

/// The driver: the status of the open repository's SCIP index.
pub fn publish(status: Option<ScipStatus>) {
    *lock(&STATUS) = status;
}

/// The session: the status to mirror with the connections.
pub fn status() -> Option<ScipStatus> {
    lock(&STATUS).clone()
}

/// The `use_scip_index` command: checks the file, asks the next live index
/// to use it (or to forget the remembered one when `path` is `None`).
pub fn use_index(path: Option<&str>) -> Result<(), ApiError> {
    let path = match path {
        Some(p) => {
            Some(check_file(Path::new(p)).map_err(|m| ApiError::new(ErrorCode::Refused, m))?)
        }
        None => None,
    };
    request(None, path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slots are process-wide: the tests that use them run one at a
    /// time.
    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn a_path_is_remembered_in_the_cache_folder_and_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let (cache, root) = (dir.path().join("cache"), dir.path().join("repo"));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(remembered(&cache, &root), None);
        let idx = dir.path().join("x y.scip");
        remember(&cache, &root, Some(&idx)).unwrap();
        assert_eq!(remembered(&cache, &root), Some(idx));
        let file = remembered_file(&cache, &root).unwrap();
        assert!(file.starts_with(&cache), "{}", file.display());
        assert!(!root.join(REMEMBERED).exists());
        remember(&cache, &root, None).unwrap();
        assert_eq!(remembered(&cache, &root), None);
        remember(&cache, &root, None).unwrap();
    }

    #[test]
    fn a_request_is_taken_by_the_open_it_names() {
        let _g = lock(&SERIAL);
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let idx = dir.path().join("index.scip");
        request(Some(a.clone()), Some(idx.clone()));
        // Another repository leaves it.
        assert_eq!(for_open(&cache, &b), None);
        assert_eq!(for_open(&cache, &a), Some(idx.clone()));
        // Remembered: the next open of `a` uses it with no request.
        assert_eq!(for_open(&cache, &a), Some(idx.clone()));
        assert_eq!(for_open(&cache, &b), None);
        // The command's request is for whichever opens next; None forgets.
        request(None, None);
        assert_eq!(for_open(&cache, &a), None);
        assert_eq!(remembered(&cache, &a), None);
        request(None, Some(idx.clone()));
        cancel_request();
        assert_eq!(for_open(&cache, &a), None);
        // A close drops the command's request, not the flag's.
        request(None, Some(idx.clone()));
        repository_closed();
        assert_eq!(for_open(&cache, &a), None);
        request(Some(b.clone()), Some(idx.clone()));
        repository_closed();
        assert_eq!(for_open(&cache, &b), Some(idx.clone()));
    }

    #[test]
    fn the_command_checks_the_file() {
        let _g = lock(&SERIAL);
        let dir = tempfile::tempdir().unwrap();
        let e = use_index(Some(&dir.path().join("none.scip").to_string_lossy())).unwrap_err();
        assert_eq!(e.code, ErrorCode::Refused);
        assert!(e.message.contains("cannot read the SCIP index"), "{e:?}");
        let e = use_index(Some(&dir.path().to_string_lossy())).unwrap_err();
        assert!(e.message.contains("not a file"), "{e:?}");
        let f = dir.path().join("index.scip");
        std::fs::write(&f, b"x").unwrap();
        use_index(Some(&f.to_string_lossy())).unwrap();
        assert_eq!(
            *lock(&REQUEST),
            Some(Request {
                root: None,
                path: Some(f.canonicalize().unwrap())
            })
        );
        cancel_request();
    }

    #[test]
    fn the_status_says_where_the_index_stands() {
        let mut r = ScipReport {
            path: PathBuf::from("/somewhere/index.scip"),
            ..ScipReport::default()
        };
        let s = status_of(&r);
        assert_eq!(
            (s.phase, s.file.as_str()),
            (ScipPhase::Reading, "index.scip")
        );
        r.summary = Some(atlas_index::ScipSummary {
            documents: 10,
            used: 8,
            stale: 2,
            ..Default::default()
        });
        assert_eq!(status_of(&r).phase, ScipPhase::Importing);
        r.done = true;
        r.replaced = 1;
        let s = status_of(&r);
        assert_eq!(
            (s.phase, s.documents, s.used, s.stale, s.replaced),
            (ScipPhase::Used, 10, 8, 2, 1)
        );
        r.dropped = true;
        assert_eq!(status_of(&r).phase, ScipPhase::Dropped);
        r.refused = Some("the SCIP index is refused: another repository".into());
        let s = status_of(&r);
        assert_eq!(s.phase, ScipPhase::Refused);
        assert!(s.reason.unwrap().contains("another repository"));
    }
}
