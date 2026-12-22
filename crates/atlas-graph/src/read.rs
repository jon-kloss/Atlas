//! Typed reads.

use atlas_core::{
    AtlasError, Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, ProblemKind,
    RepoPath, Result, Subkind,
};
use rusqlite::types::ValueRef;
use std::collections::HashMap;

use rusqlite::{OptionalExtension, Row, params, params_from_iter};

use crate::db_err;
use crate::memory::FileEdge;
use crate::store::Store;
use crate::write::{EdgeRow, NodeRow, path_value};

/// A file the store knows: id, path and content hash.
pub type KnownFile = (NodeId, RepoPath, Option<[u8; 32]>);

/// Row counts, for reports and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub nodes: u64,
    pub files: u64,
    pub symbols: u64,
    pub metrics: u64,
    pub aliases: u64,
}

/// One file that did not parse cleanly (SDD 17.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemRow {
    pub file: NodeId,
    pub path: RepoPath,
    pub problem: ProblemKind,
    /// First error line (1-based), for syntax errors.
    pub line: Option<u32>,
    /// Error nodes counted (capped at 1,000), for syntax errors; else 0.
    pub count: u32,
}

/// A node row as the API gives it: numbers mapped back to 64-bit ids, and a
/// symbol's path read from its file's row when it has none of its own
/// (story #385). Clauses name the node `n`.
pub(crate) const NODE_SELECT: &str = "SELECT n.hash, p.hash, n.kind, n.subkind, n.name, \
     coalesce(n.path, f.path), f.hash, n.start_line, n.end_line, n.lang, n.flags, n.content_hash \
     FROM node n LEFT JOIN node p ON p.id = n.parent LEFT JOIN node f ON f.id = n.file";

fn bad(what: &str, v: impl std::fmt::Display) -> AtlasError {
    AtlasError::Store(format!("unknown {what} {v} in database"))
}

fn path_of(v: ValueRef<'_>) -> Result<RepoPath> {
    let bytes = match v {
        ValueRef::Text(b) | ValueRef::Blob(b) => b,
        _ => return Err(AtlasError::Store("node path is not text or blob".into())),
    };
    RepoPath::from_bytes(bytes)
}

/// A node row of [`NODE_SELECT`]. A `parent` or `file` number whose node is
/// gone reads as none, so the cold run and the updater, which repair the
/// store, can still read it; [`crate::Graph::load`] refuses it
/// ([`Store::nodes_with_numbers`]).
fn node_from(row: &Row<'_>) -> rusqlite::Result<Result<NodeRow>> {
    let kind: u8 = row.get(2)?;
    let lang: u8 = row.get(9)?;
    let hash: Option<Vec<u8>> = row.get(11)?;
    let path = path_of(row.get_ref(5)?);
    let id = NodeId::from_i64(row.get(0)?);
    let parent: Option<i64> = row.get(1)?;
    let file: Option<i64> = row.get(6)?;
    let name: Option<String> = row.get(4)?;
    let sub: u16 = row.get(3)?;
    let (start, end, flags): (u32, u32, u32) = (row.get(7)?, row.get(8)?, row.get(10)?);
    Ok((|| {
        Ok(NodeRow {
            id,
            parent: parent.map(NodeId::from_i64),
            kind: NodeKind::from_value(kind).ok_or_else(|| bad("node kind", kind))?,
            subkind: Subkind(sub),
            name: name.unwrap_or_default(),
            path: path?,
            file: file.map(NodeId::from_i64),
            start_line: start,
            end_line: end,
            lang: Lang::from_value(lang).ok_or_else(|| bad("language", lang))?,
            flags: NodeFlags(flags),
            content_hash: match hash {
                None => None,
                Some(h) => Some(
                    <[u8; 32]>::try_from(h.as_slice())
                        .map_err(|_| AtlasError::Store("content hash is not 32 bytes".into()))?,
                ),
            },
        })
    })())
}

impl Store {
    fn nodes_where(&self, clause: &str, args: impl rusqlite::Params) -> Result<Vec<NodeRow>> {
        let mut st = self
            .conn
            .prepare_cached(&format!("{NODE_SELECT} {clause}"))
            .map_err(db_err)?;
        let rows = st.query_map(args, node_from).map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)?).collect()
    }

    /// A `meta` value.
    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")
            .map_err(db_err)?;
        let mut rows = st.query([key]).map_err(db_err)?;
        match rows.next().map_err(db_err)? {
            Some(r) => r.get(0).map_err(db_err),
            None => Ok(None),
        }
    }

    pub fn node(&self, id: NodeId) -> Result<Option<NodeRow>> {
        Ok(self
            .nodes_where("WHERE n.hash = ?1", [id.as_i64()])?
            .into_iter()
            .next())
    }

    /// The node of `kind` at `path`, the lowest id first (signed) if
    /// several.
    pub fn node_by_path(&self, path: &RepoPath, kind: NodeKind) -> Result<Option<NodeRow>> {
        let p = path_value(path);
        let mut found = if kind == NodeKind::Symbol {
            // Symbols are not in `node_path`: those with their file's path
            // through the file, the others (rare) by a scan.
            let mut v = self.nodes_where(
                &format!(
                    "WHERE n.kind = {sym} AND n.path IS NULL AND n.file IN \
                     (SELECT id FROM node WHERE path = ?1 AND kind != {sym})",
                    sym = NodeKind::Symbol.value()
                ),
                params![p],
            )?;
            v.extend(self.nodes_where(
                &format!(
                    "WHERE n.kind = {} AND n.path = ?1",
                    NodeKind::Symbol.value()
                ),
                params![p],
            )?);
            v
        } else {
            self.nodes_where(
                &format!(
                    "WHERE n.path = ?1 AND n.kind = ?2 AND n.kind != {}",
                    NodeKind::Symbol.value()
                ),
                params![p, kind.value()],
            )?
        };
        found.sort_by_key(|n| n.id.as_i64());
        Ok(found.into_iter().next())
    }

    /// Call `f` for every node of one of `kinds` (all kinds if empty), in
    /// the store's node number order: no order a caller can rely on
    /// (story #385). A parent or file whose node is gone reads as none.
    pub fn for_each_node(&self, kinds: &[NodeKind], mut f: impl FnMut(NodeRow)) -> Result<()> {
        let clause = if kinds.is_empty() {
            String::new()
        } else {
            let marks = vec!["?"; kinds.len()].join(",");
            format!("WHERE n.kind IN ({marks})")
        };
        let mut st = self
            .conn
            .prepare(&format!("{NODE_SELECT} {clause} ORDER BY n.id"))
            .map_err(db_err)?;
        let mut rows = st
            .query(params_from_iter(kinds.iter().map(|k| k.value())))
            .map_err(db_err)?;
        while let Some(r) = rows.next().map_err(db_err)? {
            f(node_from(r).map_err(db_err)??);
        }
        Ok(())
    }

    /// The nodes of `kinds` for [`crate::Graph::load`], with each one's
    /// number: one scan of `node` with no join per row (a symbol's path,
    /// when it has none, from its file). A `parent` or `file` number is
    /// mapped through the rows read, else looked up; one whose node is gone
    /// is an error.
    pub(crate) fn nodes_with_numbers(
        &self,
        kinds: &[NodeKind],
    ) -> Result<(Vec<NodeRow>, HashMap<i64, NodeId>)> {
        let clause = if kinds.is_empty() {
            String::new()
        } else {
            let marks = vec!["?"; kinds.len()].join(",");
            format!("WHERE n.kind IN ({marks})")
        };
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT n.hash, n.parent, n.kind, n.subkind, n.name, \
                 coalesce(n.path, (SELECT path FROM node WHERE id = n.file)), n.file, \
                 n.start_line, n.end_line, n.lang, n.flags, n.content_hash, n.parent, n.file, \
                 n.id FROM node n {clause}"
            ))
            .map_err(db_err)?;
        let mut rows = st
            .query(params_from_iter(kinds.iter().map(|k| k.value())))
            .map_err(db_err)?;
        let mut out = Vec::new();
        let mut raw: Vec<(Option<i64>, Option<i64>)> = Vec::new();
        let mut by_num: HashMap<i64, NodeId> = HashMap::new();
        while let Some(r) = rows.next().map_err(db_err)? {
            let mut n = node_from(r).map_err(db_err)??;
            let num: i64 = r.get(14).map_err(db_err)?;
            raw.push((r.get(12).map_err(db_err)?, r.get(13).map_err(db_err)?));
            n.parent = None;
            n.file = None;
            by_num.insert(num, n.id);
            out.push(n);
        }
        drop(rows);
        drop(st);
        let look = |num: i64, what: &str, of: NodeId| -> Result<NodeId> {
            if let Some(id) = by_num.get(&num) {
                return Ok(*id);
            }
            self.conn
                .prepare_cached("SELECT hash FROM node WHERE id = ?1")
                .and_then(|mut s| s.query_row([num], |r| r.get::<_, i64>(0)).optional())
                .map_err(db_err)?
                .map(NodeId::from_i64)
                .ok_or_else(|| {
                    AtlasError::Store(format!(
                        "node {:016x}: {what} number {num} is not in the store",
                        of.0
                    ))
                })
        };
        for (n, (p, f)) in out.iter_mut().zip(raw) {
            if let Some(p) = p {
                n.parent = Some(look(p, "parent", n.id)?);
            }
            if let Some(f) = f {
                n.file = Some(look(f, "file", n.id)?);
            }
        }
        Ok((out, by_num))
    }

    /// Every metric value as (node number, key, value), in no order: one
    /// scan of `metric`.
    pub(crate) fn for_each_metric_by_number(&self, mut f: impl FnMut(i64, u16, f64)) -> Result<()> {
        let mut st = self
            .conn
            .prepare("SELECT node, key, value FROM metric")
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        while let Some(r) = rows.next().map_err(db_err)? {
            f(
                r.get(0).map_err(db_err)?,
                r.get(1).map_err(db_err)?,
                r.get(2).map_err(db_err)?,
            );
        }
        Ok(())
    }

    /// Call `f` for every edge, in (src, dst, kind) order, ids compared as
    /// signed integers. Reads every edge into memory first.
    pub fn for_each_edge(&self, mut f: impl FnMut(EdgeRow)) -> Result<()> {
        let mut st = self
            .conn
            .prepare(
                "SELECT a.hash, b.hash, e.kind, e.confidence, e.count FROM edge e \
                 JOIN node a ON a.id = e.src JOIN node b ON b.id = e.dst",
            )
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        let mut out = Vec::new();
        while let Some(r) = rows.next().map_err(db_err)? {
            let kind: u8 = r.get(2).map_err(db_err)?;
            let conf: u8 = r.get(3).map_err(db_err)?;
            out.push(EdgeRow {
                src: NodeId::from_i64(r.get(0).map_err(db_err)?),
                dst: NodeId::from_i64(r.get(1).map_err(db_err)?),
                kind: EdgeKind::from_value(kind).ok_or_else(|| bad("edge kind", kind))?,
                confidence: Confidence::from_value(conf).ok_or_else(|| bad("confidence", conf))?,
                count: r.get(4).map_err(db_err)?,
            });
        }
        out.sort_unstable_by_key(|e| (e.src.as_i64(), e.dst.as_i64(), e.kind));
        out.into_iter().for_each(&mut f);
        Ok(())
    }

    /// Every edge at file grain (SDD 18.4; open question Q2, default (a)):
    /// an end that is a symbol becomes the file that owns it (`node.file`),
    /// any other end passes through. Rows are then merged per (src, dst,
    /// kind): `count` is the sum (saturating) and `confidence` the highest,
    /// so a pair linked only by `Possible` edges stays `Possible`. A pair
    /// whose two ends land on the same node (an edge inside one file) is
    /// left out.
    ///
    /// `f` gets the merged rows in (src, dst, kind) order, ids compared as
    /// signed integers, whatever order the table is in. Returns how many
    /// stored edges had an end that maps to no file: a symbol with no
    /// `file`, or a node number the store no longer holds.
    ///
    /// Two plain scans: `node` into a table indexed by node number (the
    /// projected 64-bit id of each number), then `edge`, each end mapped by
    /// that table. Memory while it runs: 9 bytes per node number given
    /// (holes included), 16 per symbol and 24 per stored edge.
    pub fn for_each_file_edge(&self, f: impl FnMut(EdgeRow)) -> Result<u64> {
        // No edges: skip the scan of every node.
        let any: bool = self
            .conn
            .query_row("SELECT EXISTS (SELECT 1 FROM edge)", [], |r| r.get(0))
            .map_err(db_err)?;
        if !any {
            return Ok(0);
        }
        let ends = Ends::read(self)?;
        let mut st = self
            .conn
            .prepare("SELECT src, dst, kind, confidence, count FROM edge")
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        let mut out = Projection::default();
        while let Some(r) = rows.next().map_err(db_err)? {
            out.push(
                ends.get(r.get(0).map_err(db_err)?),
                ends.get(r.get(1).map_err(db_err)?),
                r.get(2).map_err(db_err)?,
                r.get(3).map_err(db_err)?,
                r.get(4).map_err(db_err)?,
            );
        }
        drop(ends);
        out.emit(f)
    }

    /// The file-grain edges whose source is `src` (a structure node, usually
    /// a file): what [`Store::for_each_file_edge`] gives for that source, in
    /// the same order. This is one entry of an
    /// [`EdgeDelta`](crate::memory::EdgeDelta).
    pub fn file_edges_from(&self, src: NodeId) -> Result<Vec<FileEdge>> {
        let mut st = self
            .conn
            .prepare_cached(&project_from_sql())
            .map_err(db_err)?;
        let mut rows = st
            .query(params![NodeKind::Symbol.value(), src.as_i64()])
            .map_err(db_err)?;
        let mut out = Projection::default();
        while let Some(r) = rows.next().map_err(db_err)? {
            out.push(
                r.get(0).map_err(db_err)?,
                r.get(1).map_err(db_err)?,
                r.get(2).map_err(db_err)?,
                r.get(3).map_err(db_err)?,
                r.get(4).map_err(db_err)?,
            );
        }
        let mut v = Vec::new();
        out.emit(|e| {
            if e.src == src {
                v.push(FileEdge::from(e));
            }
        })?;
        Ok(v)
    }

    /// Direct children, by id (signed). Scans `node`: there is no index on
    /// `parent` (story #385); the in-memory graph has the tree.
    pub fn children(&self, id: NodeId) -> Result<Vec<NodeRow>> {
        let mut v = self.nodes_where(
            "WHERE n.parent = (SELECT id FROM node WHERE hash = ?1)",
            [id.as_i64()],
        )?;
        v.sort_by_key(|n| n.id.as_i64());
        Ok(v)
    }

    /// Symbols owned by `file`, by id (signed).
    pub fn symbols_of(&self, file: NodeId) -> Result<Vec<NodeRow>> {
        self.owned_nodes(file, NodeKind::Symbol)
    }

    /// Adapter registrations in this file, separate from lazy symbol groups.
    pub fn entries_of(&self, file: NodeId) -> Result<Vec<NodeRow>> {
        self.owned_nodes(file, NodeKind::Entry)
    }

    fn owned_nodes(&self, file: NodeId, kind: NodeKind) -> Result<Vec<NodeRow>> {
        let mut v = self.nodes_where(
            "WHERE n.file = (SELECT id FROM node WHERE hash = ?1) AND n.kind = ?2 AND n.id != n.file",
            params![file.as_i64(), kind.value()],
        )?;
        v.sort_by_key(|n| n.id.as_i64());
        Ok(v)
    }

    /// Every value of one metric, by node id (signed). A value whose node
    /// is not stored is left out.
    pub fn metrics(&self, key: MetricKey) -> Result<Vec<(NodeId, f64)>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT n.hash, m.value FROM metric m JOIN node n ON n.id = m.node \
                 WHERE m.key = ?1",
            )
            .map_err(db_err)?;
        let rows = st
            .query_map([key.value()], |r| {
                Ok((NodeId::from_i64(r.get(0)?), r.get::<_, f64>(1)?))
            })
            .map_err(db_err)?;
        let mut v: Vec<(NodeId, f64)> = rows.map(|r| r.map_err(db_err)).collect::<Result<_>>()?;
        v.sort_unstable_by_key(|(n, _)| n.as_i64());
        Ok(v)
    }

    /// The files the store knows: id, path and content hash (the input of
    /// change detection).
    pub fn known_files(&self) -> Result<Vec<KnownFile>> {
        let mut out = Vec::new();
        self.for_each_node(&[NodeKind::File], |n| {
            out.push((n.id, n.path, n.content_hash));
        })?;
        Ok(out)
    }

    /// The node an old path now belongs to.
    pub fn alias(&self, old_path: &RepoPath) -> Result<Option<NodeId>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT n.hash FROM alias a JOIN node n ON n.id = a.node WHERE a.old_path = ?1",
            )
            .map_err(db_err)?;
        let mut rows = st.query([path_value(old_path)]).map_err(db_err)?;
        match rows.next().map_err(db_err)? {
            Some(r) => Ok(Some(NodeId::from_i64(r.get(0).map_err(db_err)?))),
            None => Ok(None),
        }
    }

    /// The files that did not parse cleanly, sorted by path: those with
    /// syntax errors, those not parsed for a recorded reason (timed out, too
    /// deep, unreadable, too large) and those with no grammar. Files left
    /// out on purpose (generated, vendored, minified, links) are not
    /// problems.
    pub fn parse_problems(&self) -> Result<Vec<ProblemRow>> {
        let mut st = self
            .conn
            .prepare_cached(
                "SELECT n.hash, n.path, n.flags, c.value, l.value FROM node n \
                 LEFT JOIN metric c ON c.node = n.id AND c.key = ?1 \
                 LEFT JOIN metric l ON l.node = n.id AND l.key = ?2 \
                 WHERE n.kind = ?3 AND (n.flags & ?4 != 0 OR n.flags & ?5 != 0 \
                   OR (n.flags & ?6 != 0 AND c.value < 0))",
            )
            .map_err(db_err)?;
        let rows = st
            .query_map(
                params![
                    MetricKey::ParseErrorCount.value(),
                    MetricKey::FirstErrorLine.value(),
                    NodeKind::File.value(),
                    NodeFlags::PARSE_ERRORS.bits(),
                    NodeFlags::STRUCTURE_ONLY.bits(),
                    NodeFlags::NOT_PARSED.bits(),
                ],
                |r| {
                    let flags = NodeFlags(r.get::<_, u32>(2)?);
                    let path = path_of(r.get_ref(1)?);
                    Ok((
                        NodeId::from_i64(r.get(0)?),
                        path,
                        flags,
                        r.get::<_, Option<f64>>(3)?,
                        r.get::<_, Option<f64>>(4)?,
                    ))
                },
            )
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            let (file, path, flags, count, line) = r.map_err(db_err)?;
            let (problem, line, count) = if flags.contains(NodeFlags::PARSE_ERRORS) {
                (
                    ProblemKind::SyntaxErrors,
                    line.map(|v| v as u32),
                    count.map_or(0, |v| v.max(0.0) as u32),
                )
            } else if let Some(p) = count.and_then(ProblemKind::from_metric_code) {
                (p, None, 0)
            } else if flags.contains(NodeFlags::STRUCTURE_ONLY) {
                (ProblemKind::NoGrammar, None, 0)
            } else {
                continue;
            };
            out.push(ProblemRow {
                file,
                path: path?,
                problem,
                line,
                count,
            });
        }
        out.sort_by(|a, b| a.path.cmp(&b.path).then(a.file.cmp(&b.file)));
        Ok(out)
    }

    pub fn counts(&self) -> Result<Counts> {
        let n = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Result<u64> {
            self.conn
                .query_row(sql, args, |r| r.get::<_, i64>(0))
                .map(|v| v as u64)
                .map_err(db_err)
        };
        Ok(Counts {
            nodes: n("SELECT COUNT(*) FROM node", &[])?,
            files: n(
                "SELECT COUNT(*) FROM node WHERE kind = ?1",
                &[&NodeKind::File.value()],
            )?,
            symbols: n(
                "SELECT COUNT(*) FROM node WHERE kind = ?1",
                &[&NodeKind::Symbol.value()],
            )?,
            metrics: n("SELECT COUNT(*) FROM metric", &[])?,
            aliases: n("SELECT COUNT(*) FROM alias", &[])?,
        })
    }
}

/// The projected columns of `edge e` with its ends `a` and `b`, each looked
/// up by `node`'s primary key, and their files `fa` and `fb`; `?1` is the
/// symbol kind. For a few rows only (see [`Store::for_each_file_edge`]).
const PROJECT: &str = "SELECT CASE WHEN a.kind = ?1 THEN fa.hash ELSE a.hash END, \
                       CASE WHEN b.kind = ?1 THEN fb.hash ELSE b.hash END, \
                       e.kind, e.confidence, e.count";
const PROJECT_JOIN: &str = "LEFT JOIN node a ON a.id = e.src LEFT JOIN node fa ON fa.id = a.file \
                            LEFT JOIN node b ON b.id = e.dst LEFT JOIN node fb ON fb.id = b.file";

/// The edges whose stored source is the node `?2` (a 64-bit id) or a
/// symbol of it, projected.
fn project_from_sql() -> String {
    format!(
        "{PROJECT} FROM node s JOIN edge e ON e.src = s.id {PROJECT_JOIN} WHERE s.hash = ?2 \
         UNION ALL \
         {PROJECT} FROM node t JOIN node s ON s.file = t.id JOIN edge e ON e.src = s.id \
         {PROJECT_JOIN} WHERE t.hash = ?2 AND s.kind = ?1 AND s.id != t.id"
    )
}

/// Each node number's projected end: its own 64-bit id, or for a symbol
/// its file's; `None` for a number not stored or a symbol with no file.
struct Ends {
    ids: Vec<i64>,
    known: Vec<bool>,
}

impl Ends {
    fn read(store: &Store) -> Result<Ends> {
        let max: i64 = store
            .conn
            .query_row("SELECT coalesce(max(id), 0) FROM node", [], |r| r.get(0))
            .map_err(db_err)?;
        let len = usize::try_from(max.max(0)).unwrap_or(0) + 1;
        let mut ids = vec![0i64; len];
        let mut known = vec![false; len];
        // Symbols with their file's number, mapped once every row is read.
        let mut symbols: Vec<(usize, Option<i64>)> = Vec::new();
        let mut st = store
            .conn
            .prepare("SELECT id, hash, kind, file FROM node")
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        while let Some(r) = rows.next().map_err(db_err)? {
            let id: i64 = r.get(0).map_err(db_err)?;
            let Some(i) = usize::try_from(id).ok().filter(|i| *i < len) else {
                continue;
            };
            ids[i] = r.get(1).map_err(db_err)?;
            known[i] = true;
            let kind: u8 = r.get(2).map_err(db_err)?;
            if kind == NodeKind::Symbol.value() {
                symbols.push((i, r.get(3).map_err(db_err)?));
            }
        }
        // A file is never a symbol, so the files' entries are still their
        // own ids here.
        for (i, file) in symbols {
            match file
                .and_then(|f| usize::try_from(f).ok())
                .filter(|f| *f < len && known[*f])
            {
                Some(f) => ids[i] = ids[f],
                None => known[i] = false,
            }
        }
        Ok(Ends { ids, known })
    }

    fn get(&self, num: i64) -> Option<i64> {
        let i = usize::try_from(num).ok()?;
        (*self.known.get(i)?).then(|| self.ids[i])
    }
}

/// Projected rows waiting to be merged, 24 bytes each: (src, dst, kind,
/// confidence, count).
#[derive(Default)]
struct Projection {
    rows: Vec<(i64, i64, u8, u8, u32)>,
    no_file: u64,
}

impl Projection {
    /// Keep a row whose ends are both known and differ; count one with no
    /// file at an end; drop one inside a single node.
    fn push(&mut self, src: Option<i64>, dst: Option<i64>, kind: u8, conf: u8, count: u32) {
        match (src, dst) {
            (Some(s), Some(d)) if s != d => self.rows.push((s, d, kind, conf, count)),
            (Some(_), Some(_)) => {}
            _ => self.no_file += 1,
        }
    }

    /// Sort, merge per (src, dst, kind) and hand each merged row to `f` in
    /// that order. Returns the rows counted with no file at an end.
    fn emit(mut self, mut f: impl FnMut(EdgeRow)) -> Result<u64> {
        self.rows.sort_unstable_by_key(|&(s, d, k, _, _)| (s, d, k));
        let mut cur: Option<EdgeRow> = None;
        for (s, d, k, c, n) in self.rows {
            let confidence = Confidence::from_value(c).ok_or_else(|| bad("confidence", c))?;
            let kind = EdgeKind::from_value(k).ok_or_else(|| bad("edge kind", k))?;
            let (src, dst) = (NodeId::from_i64(s), NodeId::from_i64(d));
            match &mut cur {
                Some(e) if (e.src, e.dst, e.kind) == (src, dst, kind) => {
                    e.count = e.count.saturating_add(n);
                    e.confidence = e.confidence.max(confidence);
                }
                _ => {
                    if let Some(e) = cur.take() {
                        f(e);
                    }
                    cur = Some(EdgeRow {
                        src,
                        dst,
                        kind,
                        confidence,
                        count: n,
                    });
                }
            }
        }
        if let Some(e) = cur {
            f(e);
        }
        Ok(self.no_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(st: &Store, sql: &str) -> String {
        let mut q = st
            .raw_connection()
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let args = [i64::from(NodeKind::Symbol.value()), 1];
        let n = q.parameter_count();
        let rows = q
            .query_map(params_from_iter(&args[..n]), |r| r.get::<_, String>(3))
            .unwrap();
        rows.map(|r| r.unwrap()).collect::<Vec<_>>().join("\n")
    }

    /// The full projection as one SQL join (the plan's first form), merged
    /// the same way.
    fn by_join(st: &Store) -> (Vec<EdgeRow>, u64) {
        let sql = format!("{PROJECT} FROM edge e {PROJECT_JOIN}");
        let mut q = st.conn.prepare(&sql).unwrap();
        let mut rows = q.query([NodeKind::Symbol.value()]).unwrap();
        let mut out = Projection::default();
        while let Some(r) = rows.next().unwrap() {
            out.push(
                r.get(0).unwrap(),
                r.get(1).unwrap(),
                r.get(2).unwrap(),
                r.get(3).unwrap(),
                r.get(4).unwrap(),
            );
        }
        let mut v = Vec::new();
        let dropped = out.emit(|e| v.push(e)).unwrap();
        (v, dropped)
    }

    #[test]
    fn two_scans_equal_the_sql_join() {
        use crate::write::NodeRow;
        use atlas_core::{Lang, NodeFlags, RepoPath, Subkind};
        let mix = |mut x: u64| {
            x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x ^ (x >> 31)
        };
        let row = |id: u64, kind: NodeKind, file: Option<u64>| NodeRow {
            id: NodeId(id),
            parent: None,
            kind,
            subkind: Subkind(0),
            name: format!("n{id:x}"),
            path: RepoPath::try_from("p").unwrap(),
            file: file.map(NodeId),
            start_line: 0,
            end_line: 0,
            lang: Lang::Rust,
            flags: NodeFlags::EMPTY,
            content_hash: None,
        };
        let mut st = Store::in_memory().unwrap();
        // Ids spread over the whole signed range; 30 files with 4 symbols
        // each, a module, and two symbols with no file.
        let files: Vec<u64> = (0..30).map(mix).collect();
        let mut nodes = vec![row(mix(1000), NodeKind::Module, None)];
        let mut ends = vec![mix(1000), mix(2000), mix(2001), mix(3000)];
        for (i, f) in files.iter().enumerate() {
            nodes.push(row(*f, NodeKind::File, Some(*f)));
            ends.push(*f);
            for k in 0..4 {
                let s = mix(i as u64 * 16 + k + 100);
                nodes.push(row(s, NodeKind::Symbol, Some(*f)));
                ends.push(s);
            }
        }
        nodes.push(row(mix(2000), NodeKind::Symbol, None));
        nodes.push(row(mix(2001), NodeKind::Symbol, None));
        // mix(3000) is deleted once the edges are written: a number the
        // store no longer holds.
        nodes.push(row(mix(3000), NodeKind::Module, None));
        let mut edges = std::collections::BTreeMap::new();
        for i in 0..2000u64 {
            let r = |k: u64| mix(i << 8 ^ k ^ 0x297);
            let (src, dst) = (
                ends[(r(1) % ends.len() as u64) as usize],
                ends[(r(2) % ends.len() as u64) as usize],
            );
            let kind = EdgeKind::ALL[(r(3) % 4) as usize];
            edges.insert(
                (src, dst, kind),
                EdgeRow {
                    src: NodeId(src),
                    dst: NodeId(dst),
                    kind,
                    confidence: Confidence::ALL[(r(4) % 4) as usize],
                    count: 1 + (r(5) % 7) as u32,
                },
            );
        }
        let edges: Vec<EdgeRow> = edges.into_values().collect();
        st.write(|w| {
            w.upsert_nodes(&nodes)?;
            w.upsert_edges(&edges)
        })
        .unwrap();
        st.raw_connection()
            .execute("DELETE FROM node WHERE hash = ?1", [mix(3000) as i64])
            .unwrap();
        let mut got = Vec::new();
        let dropped = st.for_each_file_edge(|e| got.push(e)).unwrap();
        let (want, want_dropped) = by_join(&st);
        assert!(
            want.len() > 500 && want_dropped > 0,
            "{} {want_dropped}",
            want.len()
        );
        assert_eq!(got, want);
        assert_eq!(dropped, want_dropped);
        // And with no edges at all.
        st.raw_connection().execute("DELETE FROM edge", []).unwrap();
        assert_eq!(st.for_each_file_edge(|_| panic!("no edges")).unwrap(), 0);
        assert_eq!(by_join(&st), (vec![], 0));
    }

    #[test]
    fn one_source_looks_ends_up_by_key() {
        let st = Store::in_memory().unwrap();
        // The node by key or by `node_file`, then its edges by the edge
        // key, the other end by `node`'s key. No scan of `edge` or `node`.
        let one = plan(&st, &project_from_sql());
        assert!(!one.contains("SCAN"), "{one}");
        assert!(one.contains("node_file"), "{one}");
        assert!(one.contains("node_hash"), "{one}");
        assert!(one.contains("SEARCH b USING INTEGER PRIMARY KEY"), "{one}");
        assert!(one.contains("SEARCH fb USING INTEGER PRIMARY KEY"), "{one}");
    }
}
