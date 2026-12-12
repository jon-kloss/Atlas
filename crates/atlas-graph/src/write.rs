//! Batched writes in one transaction.

use atlas_core::{
    AtlasError, Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath,
    Result, Subkind,
};
use rusqlite::{Transaction, params};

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
}

impl Store {
    /// Run `f` in one transaction: committed if it returns `Ok`, rolled back
    /// otherwise.
    pub fn write<T>(&mut self, f: impl FnOnce(&mut WriteTx<'_>) -> Result<T>) -> Result<T> {
        let tx = self.conn.transaction().map_err(db_err)?;
        let out = {
            let mut w = WriteTx { tx: &tx };
            f(&mut w)?
        };
        tx.commit().map_err(db_err)?;
        Ok(out)
    }
}

impl WriteTx<'_> {
    pub(crate) fn execute_ddl(&mut self, ddl: &str) -> Result<()> {
        self.tx.execute_batch(ddl).map_err(db_err)
    }

    /// Insert or replace nodes by id.
    pub fn upsert_nodes(&mut self, rows: &[NodeRow]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached(
                "INSERT OR REPLACE INTO node (id, parent, kind, subkind, name, path, file, \
                 start_line, end_line, lang, flags, content_hash) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )
            .map_err(db_err)?;
        for r in rows {
            st.execute(params![
                r.id.as_i64(),
                r.parent.map(NodeId::as_i64),
                r.kind.value(),
                r.subkind.0,
                r.name,
                path_value(&r.path),
                r.file.map(NodeId::as_i64),
                r.start_line,
                r.end_line,
                r.lang.value(),
                r.flags.bits(),
                r.content_hash.as_ref().map(|h| h.as_slice()),
            ])
            .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete nodes and, for each, the symbols it owns, with the metrics and
    /// plots of all of them. Rows of other tables (edges, notes, aliases and so on)
    /// are not touched: their writers own that cleanup.
    pub fn delete_nodes(&mut self, ids: &[NodeId]) -> Result<()> {
        for id in ids {
            self.delete_symbols_of(*id)?;
            self.delete_rows_of(*id)?;
        }
        Ok(())
    }

    /// Delete the symbols owned by `file` (with their metrics and plots),
    /// keeping the file node.
    pub fn delete_symbols_of(&mut self, file: NodeId) -> Result<()> {
        for table in ["metric", "plot"] {
            self.tx
                .prepare_cached(&format!(
                    "DELETE FROM {table} WHERE node IN (SELECT id FROM node WHERE file = ?1 AND id != ?1)"
                ))
                .and_then(|mut s| s.execute([file.as_i64()]))
                .map_err(db_err)?;
        }
        self.tx
            .prepare_cached("DELETE FROM node WHERE file = ?1 AND id != ?1")
            .and_then(|mut s| s.execute([file.as_i64()]))
            .map_err(db_err)?;
        Ok(())
    }

    fn delete_rows_of(&mut self, id: NodeId) -> Result<()> {
        for sql in [
            "DELETE FROM metric WHERE node = ?1",
            "DELETE FROM plot WHERE node = ?1",
            "DELETE FROM node WHERE id = ?1",
        ] {
            self.tx
                .prepare_cached(sql)
                .and_then(|mut s| s.execute([id.as_i64()]))
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Set metric values, replacing any existing value for (node, key).
    pub fn set_metrics(&mut self, rows: &[(NodeId, MetricKey, f64)]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached("INSERT OR REPLACE INTO metric (node, key, value) VALUES (?1,?2,?3)")
            .map_err(db_err)?;
        for (n, k, v) in rows {
            st.execute(params![n.as_i64(), k.value(), v])
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Delete the values of `keys` for each node of `ids`.
    pub fn delete_metrics(&mut self, ids: &[NodeId], keys: &[MetricKey]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached("DELETE FROM metric WHERE node = ?1 AND key = ?2")
            .map_err(db_err)?;
        for id in ids {
            for k in keys {
                st.execute(params![id.as_i64(), k.value()])
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    /// Record old paths that now belong to a node (renames).
    pub fn add_aliases(&mut self, rows: &[(RepoPath, NodeId)]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached("INSERT OR REPLACE INTO alias (old_path, node) VALUES (?1,?2)")
            .map_err(db_err)?;
        for (p, n) in rows {
            st.execute(params![path_value(p), n.as_i64()])
                .map_err(db_err)?;
        }
        Ok(())
    }

    /// Insert or replace edges by (src, dst, kind).
    pub fn upsert_edges(&mut self, rows: &[EdgeRow]) -> Result<()> {
        let mut st = self
            .tx
            .prepare_cached(
                "INSERT OR REPLACE INTO edge (src, dst, kind, confidence, count) \
                 VALUES (?1,?2,?3,?4,?5)",
            )
            .map_err(db_err)?;
        for e in rows {
            st.execute(params![
                e.src.as_i64(),
                e.dst.as_i64(),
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
