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
        let tx = self.tx;
        let mut st = tx
            .prepare_cached(
                "INSERT INTO history (file, commit_time, author, added, removed) \
                 VALUES (?1,?2,?3,?4,?5)",
            )
            .map_err(db_err)?;
        for r in rows {
            let file = self.num(r.file, "history file")?;
            st.execute(params![file, r.commit_time, r.author, r.added, r.removed])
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
        let tx = self.tx;
        let mut st = tx
            .prepare_cached("DELETE FROM history WHERE file = ?1")
            .map_err(db_err)?;
        for f in files {
            if let Some(f) = self.num_opt(*f)? {
                st.execute([f]).map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Replace the blame rows of `file` with `(author id, lines)`. An empty
    /// list removes them. A repeated author id adds its lines.
    pub fn replace_blame(&mut self, file: NodeId, by_author: &[(u32, u32)]) -> Result<()> {
        let f = match self.num_opt(file)? {
            Some(f) => f,
            None if by_author.is_empty() => return Ok(()),
            None => return Err(crate::write::not_stored("blame file", file)),
        };
        self.tx
            .prepare_cached("DELETE FROM blame WHERE file = ?1")
            .and_then(|mut s| s.execute([f]))
            .map_err(db_err)?;
        let mut st = self
            .tx
            .prepare_cached(
                "INSERT INTO blame (file, author, lines) VALUES (?1,?2,?3) \
                 ON CONFLICT (file, author) DO UPDATE SET lines = lines + excluded.lines",
            )
            .map_err(db_err)?;
        for (a, n) in by_author {
            st.execute(params![f, a, n]).map_err(db_err)?;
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
                "SELECT ?1, commit_time, author, added, removed FROM history \
                 WHERE file = (SELECT id FROM node WHERE hash = ?1) \
                 ORDER BY commit_time, author, added, removed",
            )
            .map_err(db_err)?;
        let rows = st.query_map([file.as_i64()], row_from).map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// Call `f` for every history row, ordered by (file, commit time,
    /// author, added, removed) with signed file ids. A row whose file is not
    /// stored is left out. Reads every row into memory first.
    pub fn for_each_history(&self, mut f: impl FnMut(HistoryRow)) -> Result<()> {
        let mut st = self
            .conn
            .prepare(
                "SELECT n.hash, h.commit_time, h.author, h.added, h.removed FROM history h \
                 JOIN node n ON n.id = h.file",
            )
            .map_err(db_err)?;
        let mut out: Vec<HistoryRow> = st
            .query_map([], row_from)
            .map_err(db_err)?
            .collect::<rusqlite::Result<_>>()
            .map_err(db_err)?;
        out.sort_unstable_by_key(|r| {
            (r.file.as_i64(), r.commit_time, r.author, r.added, r.removed)
        });
        out.into_iter().for_each(&mut f);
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
            .prepare_cached(
                "SELECT author, lines FROM blame \
                 WHERE file = (SELECT id FROM node WHERE hash = ?1) ORDER BY author",
            )
            .map_err(db_err)?;
        let rows = st
            .query_map([file.as_i64()], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
    }

    /// Per blamed file, the author with the most lines and those lines, as
    /// `(file, author id, lines)`; a tie goes to the lower author id. Ordered
    /// by file row. One pass over the blame table (story #558: the Owners
    /// lens), where [`Store::blame_of`] per file would query once a file.
    pub fn blame_owners(&self) -> Result<Vec<(NodeId, u32, u32)>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT n.hash, b.author, b.lines FROM blame b JOIN node n ON n.id = b.file \
                 ORDER BY b.file, b.lines DESC, b.author",
            )
            .map_err(db_err)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    NodeId::from_i64(r.get(0)?),
                    r.get::<_, u32>(1)?,
                    r.get::<_, u32>(2)?,
                ))
            })
            .map_err(db_err)?;
        let mut out: Vec<(NodeId, u32, u32)> = Vec::new();
        for row in rows {
            let row = row.map_err(db_err)?;
            if out.last().is_none_or(|l| l.0 != row.0) {
                out.push(row);
            }
        }
        Ok(out)
    }

    /// The files that have blame rows, in signed id order.
    pub fn blamed_files(&self) -> Result<Vec<NodeId>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT DISTINCT n.hash FROM blame b JOIN node n ON n.id = b.file ORDER BY n.hash",
            )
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
                "SELECT n.hash, h.c, h.l FROM (SELECT file, count(*) AS c, \
                 sum(added) + sum(removed) AS l FROM history WHERE commit_time >= ?1 \
                 GROUP BY file) h JOIN node n ON n.id = h.file ORDER BY n.hash",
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

/// Files per query in the history summaries: well under SQLite's limit of
/// bound values.
const SUMMARY_CHUNK: usize = 500;

/// One file's history in short: the commits that touched it and when.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileHistory {
    pub file: NodeId,
    /// History rows: one per commit that changed the file.
    pub commits: u32,
    /// Committer times of the oldest and newest of them.
    pub first: i64,
    pub last: i64,
}

/// What one author did over a set of files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuthorTotals {
    /// `author.id`.
    pub author: u32,
    /// History rows of this author.
    pub commits: u64,
    /// Blamed lines of this author (0 until blame is stored).
    pub lines: u64,
}

fn placeholders(n: usize) -> String {
    let mut s = String::with_capacity(n * 2);
    for i in 0..n {
        s.push_str(if i == 0 { "?" } else { ",?" });
    }
    s
}

impl Store {
    /// Commit count and first and last commit time per file, for the files
    /// that have history; files without history are left out. Order is by
    /// file id within a chunk, so sort the result if order matters.
    pub fn file_histories(&self, files: &[NodeId]) -> Result<Vec<FileHistory>> {
        let mut out = Vec::new();
        for chunk in files.chunks(SUMMARY_CHUNK) {
            let sql = format!(
                "SELECT n.hash, count(*), min(h.commit_time), max(h.commit_time) FROM history h \
                 JOIN node n ON n.id = h.file WHERE n.hash IN ({}) GROUP BY n.hash",
                placeholders(chunk.len())
            );
            let mut st = self.conn.prepare_cached(&sql).map_err(db_err)?;
            let rows = st
                .query_map(
                    rusqlite::params_from_iter(chunk.iter().map(|f| f.as_i64())),
                    |r| {
                        Ok(FileHistory {
                            file: NodeId::from_i64(r.get(0)?),
                            commits: r.get(1)?,
                            first: r.get(2)?,
                            last: r.get(3)?,
                        })
                    },
                )
                .map_err(db_err)?;
            for r in rows {
                out.push(r.map_err(db_err)?);
            }
        }
        Ok(out)
    }

    /// Per author, the commits and blamed lines over `files`, by author id.
    pub fn author_totals(&self, files: &[NodeId]) -> Result<Vec<AuthorTotals>> {
        let mut by: std::collections::BTreeMap<u32, (u64, u64)> = Default::default();
        for chunk in files.chunks(SUMMARY_CHUNK) {
            let ph = placeholders(chunk.len());
            let args = || rusqlite::params_from_iter(chunk.iter().map(|f| f.as_i64()));
            let mut st = self
                .conn
                .prepare_cached(&format!(
                    "SELECT h.author, count(*) FROM history h JOIN node n ON n.id = h.file \
                     WHERE n.hash IN ({ph}) GROUP BY h.author"
                ))
                .map_err(db_err)?;
            let rows = st
                .query_map(args(), |r| Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?)))
                .map_err(db_err)?;
            for r in rows {
                let (a, c) = r.map_err(db_err)?;
                by.entry(a).or_default().0 += c as u64;
            }
            let mut st = self
                .conn
                .prepare_cached(&format!(
                    "SELECT b.author, sum(b.lines) FROM blame b JOIN node n ON n.id = b.file \
                     WHERE n.hash IN ({ph}) GROUP BY b.author"
                ))
                .map_err(db_err)?;
            let rows = st
                .query_map(args(), |r| Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?)))
                .map_err(db_err)?;
            for r in rows {
                let (a, l) = r.map_err(db_err)?;
                by.entry(a).or_default().1 += l as u64;
            }
        }
        Ok(by
            .into_iter()
            .map(|(author, (commits, lines))| AuthorTotals {
                author,
                commits,
                lines,
            })
            .collect())
    }

    /// The names (never the e-mails) of the authors with these ids; an id
    /// with no row is left out.
    pub fn author_names(&self, ids: &[u32]) -> Result<Vec<(u32, String)>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(SUMMARY_CHUNK) {
            let sql = format!(
                "SELECT id, name FROM author WHERE id IN ({})",
                placeholders(chunk.len())
            );
            let mut st = self.conn.prepare_cached(&sql).map_err(db_err)?;
            let rows = st
                .query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                    Ok((
                        r.get::<_, u32>(0)?,
                        r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    ))
                })
                .map_err(db_err)?;
            for r in rows {
                out.push(r.map_err(db_err)?);
            }
        }
        Ok(out)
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
