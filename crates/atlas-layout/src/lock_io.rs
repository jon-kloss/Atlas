//! Reading and writing lock files (story #89). Thin `std::fs`; on
//! WebAssembly it compiles and every call fails, and nothing uses it there.
//!
//! The only file this module creates in a repository is
//! `.atlas/layout.lock`, and only [`share`] does it. Writes go to a
//! temporary file in the same folder (removed again, also on failure), then a
//! rename.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::lock::{Lock, LockError, parse_lock};

/// File name of both locks.
pub const LOCK_NAME: &str = "layout.lock";
/// File name of the baseline: the layout straight after the last survey.
pub const BASELINE_NAME: &str = "layout.survey";
/// Folder in the repository root that holds the shared lock (SDD 15.1).
pub const SHARED_DIR: &str = ".atlas";

/// Where a lock came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `.atlas/layout.lock` in the repository. Wins over the personal lock.
    Shared,
    /// `layout.lock` in the repository's cache folder.
    Personal,
    /// Neither: the caller surveys.
    None,
}

/// Why a lock could not be used.
#[derive(Debug)]
pub enum Fault {
    /// The file could not be read, or is not UTF-8.
    Io(io::Error),
    /// The file was read and refused.
    Parse(LockError),
}

/// A lock that was found but not used, and why.
#[derive(Debug)]
pub struct Problem {
    pub source: Source,
    pub fault: Fault,
}

/// What [`load`] found.
#[derive(Debug)]
pub struct Loaded {
    pub lock: Option<Lock>,
    pub source: Source,
    /// Locks that were skipped because they could not be read, in the order
    /// tried. A corrupt shared lock lands here and the personal lock is
    /// used; the caller shows it to the user.
    pub problems: Vec<Problem>,
}

/// Path of the shared lock.
#[must_use]
pub fn shared_path(repo_root: &Path) -> PathBuf {
    repo_root.join(SHARED_DIR).join(LOCK_NAME)
}

/// Path of the personal lock.
#[must_use]
pub fn personal_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join(LOCK_NAME)
}

fn read(path: &Path) -> Result<Option<Lock>, Fault> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Fault::Io(e)),
    };
    let text = String::from_utf8(bytes)
        .map_err(|e| Fault::Io(io::Error::new(io::ErrorKind::InvalidData, e.utf8_error())))?;
    parse_lock(&text).map(Some).map_err(Fault::Parse)
}

/// The shared lock if it reads, else the personal one, else nothing. Writes
/// nothing.
#[must_use]
pub fn load(repo_root: &Path, cache_dir: &Path) -> Loaded {
    let mut problems = Vec::new();
    for (source, path) in [
        (Source::Shared, shared_path(repo_root)),
        (Source::Personal, personal_path(cache_dir)),
    ] {
        match read(&path) {
            Ok(Some(lock)) => {
                return Loaded {
                    lock: Some(lock),
                    source,
                    problems,
                };
            }
            Ok(None) => {}
            Err(fault) => problems.push(Problem { source, fault }),
        }
    }
    Loaded {
        lock: None,
        source: Source::None,
        problems,
    }
}

fn write_atomic(dir: &Path, name: &str, text: &str) -> io::Result<PathBuf> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let target = dir.join(name);
    // Unique per process and call, so two writers never share a file.
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
    let result = (|| {
        {
            // Closed at the end of the block, before the rename.
            let mut f = fs::File::create(&tmp)?;
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        // Renaming over a file that is open fails on Windows: a scanner or
        // watcher may hold it for a moment, so retry a few times.
        let mut last = Ok(());
        for attempt in 0..4 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            last = fs::rename(&tmp, &target);
            if last.is_ok() {
                break;
            }
        }
        last
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|()| target)
}

/// Writes the personal lock into `cache_dir`, creating it if needed.
pub fn save_personal(cache_dir: &Path, lock: &Lock) -> io::Result<PathBuf> {
    fs::create_dir_all(cache_dir)?;
    write_atomic(cache_dir, LOCK_NAME, &lock.to_text())
}

/// "Share layout": writes `.atlas/layout.lock` under `repo_root`, creating
/// `.atlas/` if needed. Writes nothing else in the repository.
pub fn share(repo_root: &Path, lock: &Lock) -> io::Result<PathBuf> {
    let dir = repo_root.join(SHARED_DIR);
    fs::create_dir_all(&dir)?;
    write_atomic(&dir, LOCK_NAME, &lock.to_text())
}

/// Writes the baseline, `layout.survey`, into `cache_dir` beside the
/// personal lock (story #92). Never written into the repository.
pub fn save_baseline(cache_dir: &Path, lock: &Lock) -> io::Result<PathBuf> {
    fs::create_dir_all(cache_dir)?;
    write_atomic(cache_dir, BASELINE_NAME, &lock.to_text())
}

/// The baseline in `cache_dir`: `Ok(None)` when there is none (a clone with
/// only a shared lock), an error when the file is unreadable or refused.
pub fn load_baseline(cache_dir: &Path) -> Result<Option<Lock>, Fault> {
    read(&cache_dir.join(BASELINE_NAME))
}
