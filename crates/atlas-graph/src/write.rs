//! Batched writes in one transaction.

use atlas_core::{
    AtlasError, Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath,
    Result, Subkind,
};
use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, Transaction, params};

use crate::db_err;
use crate::store::Store;

/// One row of `node`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRow {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub kind: NodeKind,
    pub subkind: Subkind,
    pub name: String,
    pub path: RepoPath,
    /// The owning file, for symbols.
    pub file: Option<NodeId>,
    pub start_line: u32,
    pub end_line: u32,
    pub lang: Lang,
    pub flags: NodeFlags,
    /// BLAKE3 of the file.
    pub content_hash: Option<[u8; 32]>,
}

/// One row of `edge`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeRow {
    pub src: NodeId,
    pub dst: NodeId,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

/// A paths binds as text when it is valid UTF-8 and as a blob otherwise.
pub(crate) fn path_value(p: &RepoPath) -> rusqlite::types::Value {
    match std::str::from_utf8(p.as_bytes()) {
        Ok(s) => rusqlite::types::Value::Text(s.to_owned()),
        Err(_) => rusqlite::types::Value::Blob(p.as_bytes().to_vec()),
    }
}

/// The writes of one transaction. Made by [`Store::write`].
pub struct WriteTx<'a> {
    pub(crate) tx: &'a Transaction<'a>,
    /// Node numbers looked up or given in this transaction, by 64-bit id
    /// (as `i64`). An entry goes when its node is deleted.
    nums: HashMap<i64, i64>,
    /// The last file whose path was read: number and path bytes.
    file_path: Option<(i64, Vec<u8>)>,
}

/// Entries of the number memo kept at most; past this it starts again.
const MEMO_MAX: usize = 1 << 21;

/// The error for a node that a row names but the store does not hold.
pub(crate) fn not_stored(what: &str, id: NodeId) -> AtlasError {
    AtlasError::Invalid(format!("{what} {:016x} is not in the store", id.0))
}

impl Store {
    /// Run `f` in one transaction: committed if it returns `Ok`, rolled back
    /// otherwise.
    pub fn write<T>(&mut self, f: impl FnOnce(&mut WriteTx<'_>) -> Result<T>) -> Result<T> {
        let tx = self.conn.transaction().map_err(db_err)?;
        let out = {
            let mut w = WriteTx {
                tx: &tx,
                nums: HashMap::new(),
                file_path: None,
            };
            f(&mut w)?
        };
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
}

/// A new node; its number is the next one (`AUTOINCREMENT`).
const INSERT_NODE: &str = "INSERT INTO node (hash, parent, kind, subkind, name, path, file, \
     start_line, end_line, lang, flags, content_hash) \
     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) RETURNING id";

/// A stored node written again in place, by number (`?1`), so it keeps
/// it. `INSERT OR REPLACE` would give it a new number, and an `UPSERT` that
/// finds the row still uses up one (`AUTOINCREMENT`).
const UPDATE_NODE: &str = "UPDATE node SET parent = ?2, kind = ?3, subkind = ?4, name = ?5, \
     path = ?6, file = ?7, start_line = ?8, end_line = ?9, lang = ?10, flags = ?11, \
     content_hash = ?12 WHERE id = ?1";

impl WriteTx<'_> {
    pub(crate) fn execute_ddl(&mut self, ddl: &str) -> Result<()> {
        self.tx.execute_batch(ddl).map_err(db_err)
    }

    /// The store's number for `id`, if the node is stored.
    pub(crate) fn num_opt(&mut self, id: NodeId) -> Result<Option<i64>> {
        if let Some(n) = self.nums.get(&id.as_i64()) {
            return Ok(Some(*n));
        }
        let n: Option<i64> = self
            .tx
            .prepare_cached("SELECT id FROM node WHERE hash = ?1")
            .and_then(|mut s| s.query_row([id.as_i64()], |r| r.get(0)).optional())
            .map_err(db_err)?;
        if let Some(n) = n {
            self.remember(id.as_i64(), n);
        }
        Ok(n)
    }

    /// The store's number for `id`; an error when the node is not stored.
    pub(crate) fn num(&mut self, id: NodeId, what: &str) -> Result<i64> {
        self.num_opt(id)?.ok_or_else(|| not_stored(what, id))
    }

    fn remember(&mut self, hash: i64, num: i64) {
        if self.nums.len() >= MEMO_MAX {
            self.nums.clear();
        }
        self.nums.insert(hash, num);
    }

    /// Forget numbers of deleted nodes (given as 64-bit ids).
    fn forget(&mut self, hashes: impl IntoIterator<Item = i64>) {
        for h in hashes {
            self.nums.remove(&h);
        }
        self.file_path = None;
    }

    /// The stored path of node number `num`, as bytes.
    fn path_of_num(&mut self, num: i64) -> Result<Option<Vec<u8>>> {
        if let Some((n, p)) = &self.file_path
            && *n == num
        {
            return Ok(Some(p.clone()));
        }
        let p: Option<Option<Vec<u8>>> =
            self.tx
                .prepare_cached("SELECT path FROM node WHERE id = ?1")
                .and_then(|mut s| {
                    s.query_row([num], |r| {
                        Ok(match r.get_ref(0)? {
                            rusqlite::types::ValueRef::Text(b)
                            | rusqlite::types::ValueRef::Blob(b) => Some(b.to_vec()),
                            _ => None,
                        })
                    })
                    .optional()
                })
                .map_err(db_err)?;
        let p = p.flatten();
        if let Some(p) = &p {
            self.file_path = Some((num, p.clone()));
        }
        Ok(p)
    }

    /// The path to store for `r` whose file is number `file`: NULL for a
    /// symbol whose path is its file's (read back from the file's row).
    fn stored_path(&mut self, r: &NodeRow, file: Option<i64>) -> Result<rusqlite::types::Value> {
        if r.kind == NodeKind::Symbol
            && let Some(f) = file
            && self.path_of_num(f)?.as_deref() == Some(r.path.as_bytes())
        {
            return Ok(rusqlite::types::Value::Null);
        }
        Ok(path_value(&r.path))
    }

    /// Insert or replace nodes by id. A node already stored keeps its
    /// number. A parent or file may be a node written later in `rows`; one
    /// that is not stored once every row is written is an error (and the
    /// transaction should be dropped).
    pub fn upsert_nodes(&mut self, rows: &[NodeRow]) -> Result<()> {
        let tx = self.tx;
        let mut ins = tx.prepare_cached(INSERT_NODE).map_err(db_err)?;
        let mut upd = tx.prepare_cached(UPDATE_NODE).map_err(db_err)?;
        // Rows whose parent or file was not stored yet: (row, number).
        let mut later: Vec<(usize, i64)> = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let parent = match r.parent {
                None => Some(None),
                Some(p) => self.num_opt(p)?.map(Some),
            };
            let file = match r.file {
                None => Some(None),
                Some(f) => self.num_opt(f)?.map(Some),
            };
            let (path, ready) = match (parent, file) {
                (Some(_), Some(f)) => (self.stored_path(r, f)?, true),
                _ => (path_value(&r.path), false),
            };
            let stored = self.num_opt(r.id)?;
            let values = params![
                stored.unwrap_or(r.id.as_i64()),
                parent.flatten(),
                r.kind.value(),
                r.subkind.0,
                r.name,
                path,
                file.flatten(),
                r.start_line,
                r.end_line,
                r.lang.value(),
                r.flags.bits(),
                r.content_hash.as_ref().map(|h| h.as_slice()),
            ];
            let num: i64 = match stored {
                Some(n) => {
                    upd.execute(values).map_err(db_err)?;
                    n
                }
                None => ins.query_row(values, |row| row.get(0)).map_err(db_err)?,
            };
            self.remember(r.id.as_i64(), num);
            if self.file_path.as_ref().is_some_and(|(n, _)| *n == num) {
                self.file_path = None;
            }
            if !ready {
                later.push((i, num));
            }
        }
        drop((ins, upd));
        for (i, num) in later {
            let r = &rows[i];
            let parent = match r.parent {
                None => None,
                Some(p) => Some(self.num(p, "parent")?),
            };
            let file = match r.file {
                None => None,
                Some(f) => Some(self.num(f, "file")?),
            };
            let path = self.stored_path(r, file)?;
            tx.prepare_cached("UPDATE node SET parent = ?2, file = ?3, path = ?4 WHERE id = ?1")
                .and_then(|mut s| s.execute(params![num, parent, file, path]))
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete nodes and, for each, the symbols it owns, with the metrics and
    /// plots of all of them. Rows of other tables (edges, notes, aliases and so on)
    /// are not touched: their writers own that cleanup. A node not stored
    /// is skipped.
    pub fn delete_nodes(&mut self, ids: &[NodeId]) -> Result<()> {
        for id in ids {
            let Some(num) = self.num_opt(*id)? else {
                continue;
            };
            self.delete_symbols_num(num, None)?;
            for sql in [
                "DELETE FROM metric WHERE node = ?1",
                "DELETE FROM plot WHERE node = ?1",
                "DELETE FROM node WHERE id = ?1",
            ] {
                self.tx
                    .prepare_cached(sql)
                    .and_then(|mut s| s.execute([num]))
                    .map_err(db_err)?;
            }
            self.forget([id.as_i64()]);
            self.mark_orphans()?;
        }
        Ok(())
    }

    /// Note that rows naming a deleted node may remain.
    fn mark_orphans(&mut self) -> Result<()> {
        self.set_meta(crate::schema::meta_key::ORPHANS, "1")
    }

    /// Delete the symbols owned by `file` (with their metrics and plots),
    /// keeping the file node.
    pub fn delete_symbols_of(&mut self, file: NodeId) -> Result<()> {
        match self.num_opt(file)? {
            Some(num) => self.delete_symbols_num(num, None),
            None => Ok(()),
        }
    }

    /// Delete the metrics and plots of every symbol owned by `file`, and
    /// the symbols not in `keep`: what [`WriteTx::delete_symbols_of`] then
    /// writing `keep` again would leave, but a kept symbol keeps its node
    /// number, so rows naming it from other files stay valid. Run after
    /// the kept symbols are written.
    pub fn retain_symbols_of(&mut self, file: NodeId, keep: &[NodeId]) -> Result<()> {
        match self.num_opt(file)? {
            Some(num) => {
                let keep: HashSet<i64> = keep.iter().map(|k| k.as_i64()).collect();
                self.delete_symbols_num(num, Some(&keep))
            }
            None => Ok(()),
        }
    }

    /// The symbols of file number `file`: metrics and plots of all, rows of
    /// those not in `keep` (all when `None`).
    fn delete_symbols_num(&mut self, file: i64, keep: Option<&HashSet<i64>>) -> Result<()> {
        // Invalidate all local evidence, including file-level facts.
        self.clear_error_facts_num(file)?;
        for table in ["metric", "plot"] {
            self.tx
                .prepare_cached(&format!(
                    "DELETE FROM {table} WHERE node IN (SELECT id FROM node WHERE file = ?1 AND id != ?1)"
                ))
                .and_then(|mut s| s.execute([file]))
                .map_err(db_err)?;
        }
        let mut gone = Vec::new();
        match keep {
            None => {
                let mut st = self
                    .tx
                    .prepare_cached("DELETE FROM node WHERE file = ?1 AND id != ?1 RETURNING hash")
                    .map_err(db_err)?;
                let rows = st
                    .query_map([file], |r| r.get::<_, i64>(0))
                    .map_err(db_err)?;
                for r in rows {
                    gone.push(r.map_err(db_err)?);
                }
            }
            Some(keep) => {
                let found: Vec<(i64, i64)> = {
                    let mut st = self
                        .tx
                        .prepare_cached("SELECT id, hash FROM node WHERE file = ?1 AND id != ?1")
                        .map_err(db_err)?;
                    st.query_map([file], |r| Ok((r.get(0)?, r.get(1)?)))
                        .map_err(db_err)?
                        .collect::<rusqlite::Result<_>>()
                        .map_err(db_err)?
                };
                let mut del = self
                    .tx
                    .prepare_cached("DELETE FROM node WHERE id = ?1")
                    .map_err(db_err)?;
                for (num, hash) in found {
                    if !keep.contains(&hash) {
                        del.execute([num]).map_err(db_err)?;
                        gone.push(hash);
                    }
                }
            }
        }
        if !gone.is_empty() {
            self.mark_orphans()?;
        }
        self.forget(gone);
        Ok(())
    }

    /// Delete the rows whose owner is a node number the store no longer
    /// holds (story #385): the edges, sites and names a deleted file owned,
    /// and the history, blame, metric, plot and alias rows of deleted
    /// nodes. With 64-bit ids these rows could be named by id after the
    /// node went; a number cannot. Edges into a deleted node owned by a
    /// file still stored stay: the resolver rewrites them. Returns how many
    /// deleted files owned edge sites or names. Scans each table once, and
    /// only when a node was deleted since the last sweep.
    pub fn delete_orphans(&mut self) -> Result<u64> {
        const LIVE: &str = "(SELECT id FROM node)";
        let marked: bool = self
            .tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM meta WHERE key = ?1 AND value = '1')",
                [crate::schema::meta_key::ORPHANS],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        if !marked {
            return Ok(0);
        }
        self.tx
            .execute(
                "DELETE FROM meta WHERE key = ?1",
                [crate::schema::meta_key::ORPHANS],
            )
            .map_err(db_err)?;
        let files: i64 = self
            .tx
            .query_row(
                &format!(
                    "SELECT count(*) FROM (SELECT file FROM edge_site WHERE file NOT IN {LIVE} \
                     UNION SELECT file FROM ref_name WHERE file NOT IN {LIVE})"
                ),
                [],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let statements = [
            format!(
                "DELETE FROM edge WHERE (src, dst, kind) IN \
                 (SELECT src, dst, kind FROM edge_site WHERE file NOT IN {LIVE})"
            ),
            format!("DELETE FROM edge_site WHERE file NOT IN {LIVE}"),
            format!("DELETE FROM call_site WHERE file NOT IN {LIVE}"),
            format!("DELETE FROM call_revision WHERE file NOT IN {LIVE}"),
            format!("DELETE FROM ref_name WHERE file NOT IN {LIVE}"),
            format!("DELETE FROM history WHERE file NOT IN {LIVE}"),
            format!("DELETE FROM blame WHERE file NOT IN {LIVE}"),
            format!("DELETE FROM metric WHERE node NOT IN {LIVE}"),
            format!("DELETE FROM plot WHERE node NOT IN {LIVE}"),
            format!("DELETE FROM alias WHERE node NOT IN {LIVE}"),
        ];
        for sql in &statements {
            self.tx.execute(sql, []).map_err(db_err)?;
        }
        Ok(files.max(0) as u64)
    }

    /// Set metric values, replacing any existing value for (node, key).
    pub fn set_metrics(&mut self, rows: &[(NodeId, MetricKey, f64)]) -> Result<()> {
        let tx = self.tx;
        let mut st = tx
            .prepare_cached("INSERT OR REPLACE INTO metric (node, key, value) VALUES (?1,?2,?3)")
            .map_err(db_err)?;
        for (n, k, v) in rows {
            let n = self.num(*n, "metric node")?;
            st.execute(params![n, k.value(), v]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete the values of `keys` for each node of `ids`.
    pub fn delete_metrics(&mut self, ids: &[NodeId], keys: &[MetricKey]) -> Result<()> {
        let tx = self.tx;
        let mut st = tx
            .prepare_cached("DELETE FROM metric WHERE node = ?1 AND key = ?2")
            .map_err(db_err)?;
        for id in ids {
            let Some(n) = self.num_opt(*id)? else {
                continue;
            };
            for k in keys {
                st.execute(params![n, k.value()]).map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Record old paths that now belong to a node (renames).
    pub fn add_aliases(&mut self, rows: &[(RepoPath, NodeId)]) -> Result<()> {
        let tx = self.tx;
        let mut st = tx
            .prepare_cached("INSERT OR REPLACE INTO alias (old_path, node) VALUES (?1,?2)")
            .map_err(db_err)?;
        for (p, n) in rows {
            let n = self.num(*n, "alias node")?;
            st.execute(params![path_value(p), n]).map_err(db_err)?;
        }
        Ok(())
    }

    /// Insert or replace edges by (src, dst, kind).
    pub fn upsert_edges(&mut self, rows: &[EdgeRow]) -> Result<()> {
        let tx = self.tx;
        let mut st = tx
            .prepare_cached(
                "INSERT OR REPLACE INTO edge (src, dst, kind, confidence, count) \
                 VALUES (?1,?2,?3,?4,?5)",
            )
            .map_err(db_err)?;
        for e in rows {
            let (src, dst) = (
                self.num(e.src, "edge source")?,
                self.num(e.dst, "edge target")?,
            );
            st.execute(params![
                src,
                dst,
                e.kind.value(),
                e.confidence.value(),
                e.count
            ])
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Set a `meta` value.
    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<()> {
        if key.is_empty() {
            return Err(AtlasError::Invalid("empty meta key".into()));
        }
        self.tx
            .prepare_cached("INSERT OR REPLACE INTO meta (key, value) VALUES (?1,?2)")
            .and_then(|mut s| s.execute([key, value]))
            .map_err(db_err)?;
        Ok(())
    }
}
