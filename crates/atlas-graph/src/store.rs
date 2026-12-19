//! Creating and opening the database.

use std::path::Path;

use atlas_core::{AtlasError, Result};
use rusqlite::{Connection, OpenFlags};

use crate::db_err;
use crate::schema::{DDL, SCHEMA_VERSION, meta_key};

/// An open store.
pub struct Store {
    pub(crate) conn: Connection,
}

const PRAGMAS: &str =
    "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;";

impl Store {
    /// Make a live session's connection interruptible during both long
    /// statements (including FTS5 optimize) and waits for another writer.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn cancel_on(&mut self, stop: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<()> {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        // Keep SQLite's five-second lock budget outside shutdown. A
        // progress callback alone never runs while SQLite waits on a lock.
        let busy = stop.clone();
        let mut since = Instant::now();
        self.conn
            .busy_handler(Some(move |attempt| {
                if attempt == 0 {
                    since = Instant::now();
                }
                if busy.load(Ordering::Relaxed) || since.elapsed() >= Duration::from_secs(5) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
                true
            }))
            .map_err(db_err)?;
        self.conn
            .progress_handler(1000, Some(move || stop.load(Ordering::Relaxed)))
            .map_err(db_err)
    }

    /// Create a new database at `path` (the file must not exist), with its
    /// folder `0700` and the file `0600` on Unix.
    pub fn create(path: &Path) -> Result<Store> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            make_private_dir(dir)?;
        }
        create_private_file(path)?;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_err)?;
        let mut store = Store { conn };
        if let Err(e) = store.init() {
            drop(store);
            for suffix in ["", "-wal", "-shm"] {
                let mut name = path.as_os_str().to_owned();
                name.push(suffix);
                let _ = std::fs::remove_file(name);
            }
            return Err(e);
        }
        Ok(store)
    }

    /// Open an existing database for reading and writing, with no version or
    /// integrity check and no writer lock: use `session::Session` for those.
    pub fn open(path: &Path) -> Result<Store> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_err)?;
        conn.execute_batch(PRAGMAS).map_err(db_err)?;
        Ok(Store { conn })
    }

    /// Open an existing database read-only.
    pub fn open_read_only(path: &Path) -> Result<Store> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_err)?;
        Ok(Store { conn })
    }

    /// Open an existing database read-only and immutable: SQLite takes no
    /// locks and creates no `-wal` or `-shm` file, so looking changes nothing
    /// on disk. Rows a live writer has not yet checkpointed are not seen.
    pub fn open_immutable(path: &Path) -> Result<Store> {
        let text = path
            .to_str()
            .ok_or_else(|| AtlasError::Invalid("the index path is not valid UTF-8".into()))?;
        let mut uri = String::from("file:");
        for c in text.chars() {
            match c {
                '%' => uri.push_str("%25"),
                '?' => uri.push_str("%3f"),
                '#' => uri.push_str("%23"),
                c => uri.push(c),
            }
        }
        uri.push_str("?immutable=1");
        let conn = Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_NO_MUTEX
                | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(db_err)?;
        Ok(Store { conn })
    }

    /// `PRAGMA data_version`: changes when another connection commits to the
    /// file, so a reader can poll it cheaply to learn the writer wrote.
    pub fn data_version(&self) -> Result<i64> {
        self.conn
            .query_row("PRAGMA data_version", [], |r| r.get(0))
            .map_err(db_err)
    }

    /// Rewrite the database packed (SQLite `VACUUM`): no free pages, every
    /// page filled in key order. Then the write-ahead log is checkpointed
    /// and truncated. Needs free disk about the size of the file while it
    /// runs; must not be called inside a transaction (story #385).
    pub fn vacuum(&mut self) -> Result<()> {
        self.conn.execute_batch("VACUUM;").map_err(db_err)?;
        self.conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(db_err)
    }

    /// The database file, or `None` for an in-memory store.
    pub fn file_path(&self) -> Option<std::path::PathBuf> {
        self.conn
            .path()
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from)
    }

    /// A fresh in-memory store with the schema.
    pub fn in_memory() -> Result<Store> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        let mut store = Store { conn };
        store.init()?;
        Ok(store)
    }

    fn init(&mut self) -> Result<()> {
        // journal_mode returns a row, so run it as a query-tolerant batch.
        self.conn.execute_batch(PRAGMAS).map_err(db_err)?;
        self.write(|tx| {
            tx.execute_ddl(DDL)?;
            tx.set_meta(meta_key::SCHEMA_VERSION, &SCHEMA_VERSION.to_string())?;
            tx.set_meta(meta_key::ATLAS_VERSION, atlas_core::VERSION)
        })
    }
}

pub(crate) fn make_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| AtlasError::io_at(dir, &e))
    }
    #[cfg(not(unix))]
    {
        // Windows: the default ACL of the cache folder is accepted (story #62).
        std::fs::create_dir_all(dir).map_err(|e| AtlasError::io_at(dir, &e))
    }
}

fn create_private_file(path: &Path) -> Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .map(drop)
        .map_err(|e| AtlasError::io_at(path, &e))
}

impl Store {
    #[doc(hidden)]
    /// The underlying connection, for tests and tools that read tables the
    /// typed API does not cover yet.
    pub fn raw_connection(&self) -> &Connection {
        &self.conn
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn progress_interrupts_an_active_text_merge() {
        let mut store = Store::in_memory().unwrap();
        // Small pages and separate commits give optimize enough segment
        // writes to reach the progress callback without a competing writer.
        store
            .conn
            .execute_batch("INSERT INTO text_index(text_index, rank) VALUES ('pgsz', 128)")
            .unwrap();
        for _ in 0..3 {
            store
                .conn
                .execute_batch(
                    "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<4096)
                     INSERT INTO text_index(ident) SELECT 'term' || i FROM n",
                )
                .unwrap();
        }
        let stop = Arc::new(AtomicBool::new(false));
        store.cancel_on(Arc::clone(&stop)).unwrap();
        // Only the SQLite callback sees this flag, after execution begins.
        stop.store(true, Ordering::Relaxed);
        let err = store.optimize_text().unwrap_err();
        assert!(err.to_string().contains("interrupted"), "{err}");
        stop.store(false, Ordering::Relaxed);
        store.optimize_text().unwrap();
        assert_eq!(store.text_rows().unwrap(), 3 * 4096);
    }
}
