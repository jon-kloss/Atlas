//! Git history in the store (SDD 18.4 `history`; `author` and `blame` are
//! additions, open question Q18): reads and writes for the rows the history
//! lenses use (story #314).
//!
//! Times are stored as git gives them; no "now" is stored, so a window
//! (30, 90, 365 days or all time) is applied at read time.

use atlas_core::{NodeId, Result};
use rusqlite::params;

use crate::db_err;
use crate::store::Store;
use crate::write::WriteTx;

/// One row of `history`: one file in one commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HistoryRow {
    pub file: NodeId,
    /// Committer time, seconds since the epoch.
    pub commit_time: i64,
    /// `author.id`.
    pub author: u32,
    pub added: u32,
    pub removed: u32,
}

/// One row of `author`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorRow {
    pub id: u32,
    pub name: String,
    pub email: String,
}

impl WriteTx<'_> {
    /// Insert or replace authors by id.
    pub fn replace_authors(&mut self, rows: &[(u32, &str, &str)]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached("INSERT OR REPLACE INTO author (id, name, email) VALUES (?1,?2,?3)")
            .map_err(db_err)?;
        for (id, name, email) in rows {
            st.execute(params![id, name, email]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete every author.
    pub fn clear_authors(&mut self) -> Result<()> {
        self.tx.execute("DELETE FROM author", []).map_err(db_err)?;
        Ok(())
    }

    /// Append history rows. Rows are not deduplicated.
    pub fn append_history(&mut self, rows: &[HistoryRow]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached(
                "INSERT INTO history (file, commit_time, author, added, removed) \
                 VALUES (?1,?2,?3,?4,?5)",
            )
            .map_err(db_err)?;
        for r in rows {
            st.execute(params![
                r.file.as_i64(),
                r.commit_time,
                r.author,
                r.added,
                r.removed
            ])
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete every history row.
    pub fn clear_history(&mut self) -> Result<()> {
        self.tx.execute("DELETE FROM history", []).map_err(db_err)?;
        Ok(())
    }

    /// Delete the history rows of `files`.
    pub fn delete_history_of(&mut self, files: &[NodeId]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached("DELETE FROM history WHERE file = ?1")
            .map_err(db_err)?;
        for f in files {
            st.execute([f.as_i64()]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Replace the blame rows of `file` with `(author id, lines)`. An empty
    /// list removes them. A repeated author id adds its lines.
    pub fn replace_blame(&mut self, file: NodeId, by_author: &[(u32, u32)]) -> Result<()> {
        self.tx
            .prepare_cached("DELETE FROM blame WHERE file = ?1")
            .and_then(|mut s| s.execute([file.as_i64()]))
            .map_err(db_err)?;
        let mut st = self
            .tx
            .prepare_cached(
                "INSERT INTO blame (file, author, lines) VALUES (?1,?2,?3) \
                 ON CONFLICT (file, author) DO UPDATE SET lines = lines + excluded.lines",
            )
            .map_err(db_err)?;
        for (a, n) in by_author {
            st.execute(params![file.as_i64(), a, n]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete every blame row.
    pub fn clear_blame(&mut self) -> Result<()> {
        self.tx.execute("DELETE FROM blame", []).map_err(db_err)?;
        Ok(())
    }
}

impl Store {
    /// A file's history rows in time order (then author, added, removed).
    pub fn history_of(&self, file: NodeId) -> Result<Vec<HistoryRow>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT file, commit_time, author, added, removed FROM history \
                 WHERE file = ?1 ORDER BY commit_time, author, added, removed",
            )
            .map_err(db_err)?;
        let rows = st.query_map([file.as_i64()], row_from).map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// Call `f` for every history row, ordered by (file, commit time,
    /// author, added, removed) with signed file ids.
    pub fn for_each_history(&self, mut f: impl FnMut(HistoryRow)) -> Result<()> {
        let mut st = self
            .conn
            .prepare(
                "SELECT file, commit_time, author, added, removed FROM history \
                 ORDER BY file, commit_time, author, added, removed",
            )
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        while let Some(r) = rows.next().map_err(db_err)? {
            f(row_from(r).map_err(db_err)?);
        }
        Ok(())
    }

    /// Number of history rows.
    pub fn history_count(&self) -> Result<u64> {
        self.conn
            .query_row("SELECT count(*) FROM history", [], |r| r.get::<_, i64>(0))
            .map(|n| n as u64)
            .map_err(db_err)
    }

    /// Every author, by id.
    pub fn authors(&self) -> Result<Vec<AuthorRow>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT id, name, email FROM author ORDER BY id")
            .map_err(db_err)?;
        let rows = st
            .query_map([], |r| {
                Ok(AuthorRow {
                    id: r.get(0)?,
                    name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    email: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                })
            })
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// A file's blame as `(author id, lines)`, by author id.
    pub fn blame_of(&self, file: NodeId) -> Result<Vec<(u32, u32)>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT author, lines FROM blame WHERE file = ?1 ORDER BY author")
            .map_err(db_err)?;
        let rows = st
            .query_map([file.as_i64()], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// The files that have blame rows, in signed id order.
    pub fn blamed_files(&self) -> Result<Vec<NodeId>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT DISTINCT file FROM blame ORDER BY file")
            .map_err(db_err)?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(db_err)?;
        rows.map(|r| r.map(NodeId::from_i64).map_err(db_err))
            .collect()
    }

    /// Per file, the commits and the lines (added plus removed) of the
    /// history rows at or after `cutoff` (seconds since the epoch; use
    /// `i64::MIN` for all time). Files with no row in the window are left
    /// out. Ordered by signed file id. A `GROUP BY` over the `history_file`
    /// index.
    pub fn churn_since(&self, cutoff: i64) -> Result<Vec<(NodeId, u32, u64)>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT file, count(*), sum(added) + sum(removed) FROM history \
                 WHERE commit_time >= ?1 GROUP BY file ORDER BY file",
            )
            .map_err(db_err)?;
        let rows = st
            .query_map([cutoff], |r| {
                Ok((
                    NodeId::from_i64(r.get(0)?),
                    r.get::<_, u32>(1)?,
                    r.get::<_, i64>(2)? as u64,
                ))
            })
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }
}

fn row_from(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryRow> {
    Ok(HistoryRow {
        file: NodeId::from_i64(r.get(0)?),
        commit_time: r.get(1)?,
        author: r.get(2)?,
        added: r.get(3)?,
        removed: r.get(4)?,
    })
}
