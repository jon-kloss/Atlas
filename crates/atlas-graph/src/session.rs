//! Opening a repository's index in every state (SDD 18.4, 21).
//!
//! A repository folder holds `index.sqlite`, the lock file `index.lock` and,
//! while a rebuild runs, `index.building.sqlite`. The process that holds the
//! lock is the [`Role::Writer`]; every other process is a [`Role::Reader`] and
//! only reads. An index of another schema version, or a damaged one, is never
//! migrated or deleted up front: it stays readable (when it can be read) until
//! the new one is finished and renamed over it.
//!
//! Not available on WebAssembly (file locks, a folder on disk).

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use atlas_core::{AtlasError, Result};

use crate::db_err;
use crate::location::INDEX_FILE;
use crate::schema::{SCHEMA_VERSION, meta_key};
use crate::store::{Store, make_private_dir};

/// The lock file name inside a repository folder.
pub const LOCK_FILE: &str = "index.lock";
/// The file a rebuild writes to before it replaces [`INDEX_FILE`].
pub const BUILDING_FILE: &str = "index.building.sqlite";

const SWAP_ATTEMPTS: u32 = 5;
const SWAP_WAIT: Duration = Duration::from_millis(100);

/// What this process may do with the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Holds the writer lock.
    Writer,
    /// Another process holds the lock: read only.
    Reader,
}

/// What was found in `index.sqlite` when the session opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexState {
    /// Right schema version, passes the integrity check.
    Current,
    /// No index file yet.
    Missing,
    /// Readable, but written by another schema version (`None`: no version).
    WrongVersion { found: Option<u32> },
    /// Cannot be opened or fails the check; the message says why.
    Damaged(String),
}

/// An opened repository index. Dropping it releases the writer lock.
pub struct Session {
    pub role: Role,
    pub state: IndexState,
    dir: PathBuf,
    /// Held for its lock; `Some` exactly for a writer.
    _lock: Option<File>,
    current: Option<Store>,
}

fn index_file(dir: &Path) -> PathBuf {
    dir.join(INDEX_FILE)
}

fn building_file(dir: &Path) -> PathBuf {
    dir.join(BUILDING_FILE)
}

fn with_suffix(base: &Path, suffix: &str) -> PathBuf {
    let mut name = base.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn remove_sqlite_files(base: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(with_suffix(base, suffix));
    }
}

/// Take the writer lock of `dir`. `Ok(None)` when another handle holds it.
fn try_lock(dir: &Path) -> Result<Option<File>> {
    let path = dir.join(LOCK_FILE);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| AtlasError::io_at(&path, &e))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(AtlasError::io_at(&path, &e)),
    }
}

/// Look at `path` without changing it.
fn detect(path: &Path) -> (IndexState, Option<Store>) {
    if !path.exists() {
        return (IndexState::Missing, None);
    }
    let store = match Store::open_read_only(path) {
        Ok(s) => s,
        Err(e) => return (IndexState::Damaged(e.to_string()), None),
    };
    let conn = store.raw_connection();
    let check: rusqlite::Result<String> = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0));
    match check {
        Ok(s) if s == "ok" => {}
        Ok(s) => return (IndexState::Damaged(s), None),
        Err(e) => return (IndexState::Damaged(e.to_string()), None),
    }
    let has_meta: rusqlite::Result<bool> = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')",
        [],
        |r| r.get(0),
    );
    match has_meta {
        Ok(true) => {}
        Ok(false) => return (IndexState::WrongVersion { found: None }, Some(store)),
        Err(e) => return (IndexState::Damaged(e.to_string()), None),
    }
    let found = match store.meta(meta_key::SCHEMA_VERSION) {
        Ok(v) => v.and_then(|v| v.parse::<u32>().ok()),
        Err(e) => return (IndexState::Damaged(e.to_string()), None),
    };
    if found == Some(SCHEMA_VERSION) {
        (IndexState::Current, Some(store))
    } else {
        (IndexState::WrongVersion { found }, Some(store))
    }
}

impl Session {
    /// Open the index of the repository folder `repo_dir` (see
    /// [`crate::location::repo_dir_for`]). The first process to ask becomes
    /// the writer, creates the folder if needed and deletes the leftover
    /// building file of a crashed rebuild. A writer with a current index gets
    /// it read-write; in every other case [`Session::current`] is read-only.
    pub fn open(repo_dir: &Path) -> Result<Session> {
        if !repo_dir.is_dir() {
            make_private_dir(repo_dir)?;
        }
        let lock = try_lock(repo_dir)?;
        let role = if lock.is_some() {
            Role::Writer
        } else {
            Role::Reader
        };
        let mut session = Session {
            role,
            state: IndexState::Missing,
            dir: repo_dir.to_path_buf(),
            _lock: lock,
            current: None,
        };
        if role == Role::Writer {
            remove_sqlite_files(&building_file(repo_dir));
        }
        session.load()?;
        Ok(session)
    }

    fn load(&mut self) -> Result<()> {
        self.current = None;
        let path = index_file(&self.dir);
        let (state, store) = detect(&path);
        self.state = state;
        self.current = match (&self.state, self.role, store) {
            (IndexState::Current, Role::Writer, Some(ro)) => {
                drop(ro);
                Some(Store::open(&path)?)
            }
            (IndexState::Current | IndexState::WrongVersion { .. }, _, ro) => ro,
            _ => None,
        };
        Ok(())
    }

    /// The repository folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The last good index: read-write for a writer on a current index,
    /// read-only otherwise. `None` when missing or damaged.
    pub fn current(&self) -> Option<&Store> {
        self.current.as_ref()
    }

    /// As [`Session::current`], mutable. Only a writer's current index can be
    /// written; any other store is opened read-only and refuses writes.
    pub fn current_mut(&mut self) -> Option<&mut Store> {
        self.current.as_mut()
    }

    /// Look at the folder again. A reader keeps reading the file it opened
    /// until it calls this, for example after the writer swapped in a new
    /// index.
    pub fn reload(&mut self) -> Result<()> {
        self.load()
    }

    /// Start a rebuild: a fresh store in `index.building.sqlite`. The current
    /// index stays untouched and readable. Writer only.
    pub fn begin_rebuild(&mut self) -> Result<Store> {
        self.require_writer()?;
        let path = building_file(&self.dir);
        remove_sqlite_files(&path);
        Store::create(&path)
    }

    /// Replace the index with a finished rebuild: checkpoint, close, rename
    /// over `index.sqlite`, reopen. The rename is retried a few times (Windows
    /// refuses while another process holds the old file); if it still fails
    /// the old index stays in place, the building file is kept and the error
    /// is returned.
    pub fn finish_rebuild(&mut self, built: Store) -> Result<()> {
        self.require_writer()?;
        let conn = built.raw_connection();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(db_err)?;
        // Leave a file with no -wal or -shm beside it; `Store::open` turns WAL
        // back on.
        conn.query_row("PRAGMA journal_mode=DELETE", [], |_| Ok(()))
            .map_err(db_err)?;
        drop(built);
        // Close the old index before touching its files.
        self.current = None;
        let target = index_file(&self.dir);
        let building = building_file(&self.dir);
        let mut last = None;
        for attempt in 0..SWAP_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(SWAP_WAIT);
            }
            match std::fs::rename(&building, &target) {
                Ok(()) => {
                    // The old file's leftovers must not meet the new file.
                    for suffix in ["-wal", "-shm", "-journal"] {
                        let _ = std::fs::remove_file(with_suffix(&target, suffix));
                    }
                    remove_sqlite_files(&building);
                    return self.load();
                }
                Err(e) => last = Some(e),
            }
        }
        let _ = self.load();
        let err = last.expect("at least one attempt ran");
        Err(AtlasError::io_at(&target, &err))
    }

    /// Give up a rebuild (for example after an error): delete the building
    /// file. The current index is not touched.
    pub fn abandon_rebuild(&mut self) {
        if self.role == Role::Writer {
            remove_sqlite_files(&building_file(&self.dir));
        }
    }

    fn require_writer(&self) -> Result<()> {
        if self.role == Role::Writer {
            Ok(())
        } else {
            Err(AtlasError::Invalid(
                "another process is writing this index".into(),
            ))
        }
    }
}

/// Delete a repository's whole cache folder ("Forget this repo"). Fails with a
/// clear error while another process, or another session in this one, holds
/// the writer lock; a missing folder is not an error.
pub fn forget(repo_dir: &Path) -> Result<()> {
    if !repo_dir.exists() {
        return Ok(());
    }
    let Some(lock) = try_lock(repo_dir)? else {
        return Err(AtlasError::Invalid(format!(
            "{}: another process is using this index",
            repo_dir.display()
        )));
    };
    // Windows cannot delete an open file. Another process can take the lock in
    // the instant between this drop and the removal; its files then go too.
    drop(lock);
    std::fs::remove_dir_all(repo_dir).map_err(|e| AtlasError::io_at(repo_dir, &e))
}
