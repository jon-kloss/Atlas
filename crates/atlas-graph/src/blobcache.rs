//! Raw access to the `parse_cache` table (SDD 18.2). This crate only moves
//! opaque payloads; it does not know what a payload holds.

use atlas_core::{Lang, Result};
use rusqlite::{OptionalExtension, params};

use crate::db_err;
use crate::store::Store;
use crate::write::WriteTx;

/// One cache row to write.
pub struct CacheRow<'a> {
    pub content_hash: [u8; 32],
    pub lang: Lang,
    pub fingerprint: u64,
    pub payload: &'a [u8],
}

impl Store {
    /// The payload for (`content_hash`, `lang`) when it was written with
    /// `fingerprint`; a row with another fingerprint is a miss.
    pub fn cache_get(
        &self,
        content_hash: &[u8; 32],
        lang: Lang,
        fingerprint: u64,
    ) -> Result<Option<Vec<u8>>> {
        self.conn
            .prepare_cached(
                "SELECT payload FROM parse_cache \
                 WHERE content_hash = ?1 AND lang = ?2 AND fingerprint = ?3",
            )
            .and_then(|mut s| {
                s.query_row(
                    params![content_hash.as_slice(), lang.value(), fingerprint as i64],
                    |r| r.get(0),
                )
                .optional()
            })
            .map_err(db_err)
    }

    /// Bytes of payload held by the cache.
    pub fn cache_bytes(&self) -> Result<u64> {
        self.conn
            .query_row(
                "SELECT COALESCE(SUM(LENGTH(payload) + 40), 0) FROM parse_cache",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n as u64)
            .map_err(db_err)
    }

    /// Number of cache entries.
    pub fn cache_entries(&self) -> Result<u64> {
        self.conn
            .query_row("SELECT COUNT(*) FROM parse_cache", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n as u64)
            .map_err(db_err)
    }

    /// Bytes of the database pages in use (the file less its free pages).
    pub fn used_bytes(&self) -> Result<u64> {
        let pragma = |name: &str| -> Result<i64> {
            self.conn
                .query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
                .map_err(db_err)
        };
        let pages = pragma("page_count")? - pragma("freelist_count")?;
        Ok((pages.max(0) * pragma("page_size")?) as u64)
    }
}

impl WriteTx<'_> {
    /// Insert entries, replacing the row of the same (hash, language), which
    /// is how an entry with an old fingerprint is overwritten.
    pub fn cache_put_many(&mut self, rows: &[CacheRow<'_>], now: i64) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached(
                "INSERT OR REPLACE INTO parse_cache \
                 (content_hash, lang, fingerprint, payload, last_used) VALUES (?1,?2,?3,?4,?5)",
            )
            .map_err(db_err)?;
        for r in rows {
            st.execute(params![
                r.content_hash.as_slice(),
                r.lang.value(),
                r.fingerprint as i64,
                r.payload,
                now
            ])
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Mark entries as used at `now`. A row used within the last day is left
    /// alone: rewriting `last_used` rewrites the whole payload record.
    pub fn cache_touch(&mut self, keys: &[([u8; 32], Lang)], now: i64) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached(
                "UPDATE parse_cache SET last_used = ?3 \
                 WHERE content_hash = ?1 AND lang = ?2 AND last_used < ?3 - 86400",
            )
            .map_err(db_err)?;
        for (hash, lang) in keys {
            st.execute(params![hash.as_slice(), lang.value(), now])
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete entries last used before `cutoff`; returns how many.
    pub fn cache_prune(&mut self, cutoff: i64) -> Result<u64> {
        self.tx
            .prepare_cached("DELETE FROM parse_cache WHERE last_used < ?1")
            .and_then(|mut s| s.execute([cutoff]))
            .map(|n| n as u64)
            .map_err(db_err)
    }
}
