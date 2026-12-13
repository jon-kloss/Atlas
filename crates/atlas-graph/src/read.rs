//! Typed reads.

use atlas_core::{
    AtlasError, Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, ProblemKind,
    RepoPath, Result, Subkind,
};
use rusqlite::types::ValueRef;
use rusqlite::{Row, params, params_from_iter};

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

const NODE_COLS: &str = "id, parent, kind, subkind, name, path, file, start_line, end_line, \
                         lang, flags, content_hash";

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
            .prepare_cached(&format!("SELECT {NODE_COLS} FROM node {clause}"))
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
            .nodes_where("WHERE id = ?1", [id.as_i64()])?
            .into_iter()
            .next())
    }

    /// The node of `kind` at `path`, the lowest id first if several.
    pub fn node_by_path(&self, path: &RepoPath, kind: NodeKind) -> Result<Option<NodeRow>> {
        Ok(self
            .nodes_where(
                "WHERE path = ?1 AND kind = ?2 ORDER BY id LIMIT 1",
                params![path_value(path), kind.value()],
            )?
            .into_iter()
            .next())
    }

    /// Call `f` for every node of one of `kinds` (all kinds if empty), in
    /// SQL id order (signed; see the crate docs).
    pub fn for_each_node(&self, kinds: &[NodeKind], mut f: impl FnMut(NodeRow)) -> Result<()> {
        let clause = if kinds.is_empty() {
            String::new()
        } else {
            let marks = vec!["?"; kinds.len()].join(",");
            format!("WHERE kind IN ({marks})")
        };
        let mut st = self
            .conn
            .prepare(&format!(
                "SELECT {NODE_COLS} FROM node {clause} ORDER BY id"
            ))
            .map_err(db_err)?;
        let mut rows = st
            .query(params_from_iter(kinds.iter().map(|k| k.value())))
            .map_err(db_err)?;
        while let Some(r) = rows.next().map_err(db_err)? {
            f(node_from(r).map_err(db_err)??);
        }
        Ok(())
    }

    /// Call `f` for every edge, in (src, dst, kind) order of the primary key
    /// (signed ids).
    pub fn for_each_edge(&self, mut f: impl FnMut(EdgeRow)) -> Result<()> {
        let mut st = self
            .conn
            .prepare("SELECT src, dst, kind, confidence, count FROM edge ORDER BY src, dst, kind")
            .map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        while let Some(r) = rows.next().map_err(db_err)? {
            let kind: u8 = r.get(2).map_err(db_err)?;
            let conf: u8 = r.get(3).map_err(db_err)?;
            f(EdgeRow {
                src: NodeId::from_i64(r.get(0).map_err(db_err)?),
                dst: NodeId::from_i64(r.get(1).map_err(db_err)?),
                kind: EdgeKind::from_value(kind).ok_or_else(|| bad("edge kind", kind))?,
                confidence: Confidence::from_value(conf).ok_or_else(|| bad("confidence", conf))?,
                count: r.get(4).map_err(db_err)?,
            });
        }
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
    /// `file`. An end that is not in `node` at all passes through unchanged;
    /// the caller decides what an unknown id means.
    ///
    /// Two plain scans, joined in memory: the symbols' owning files
    /// (`node`, symbols only), then `edge` in key order, sources mapped by a
    /// cursor, then destinations after a sort by destination. A join in SQL
    /// that looks each end up by `node`'s primary key measured 3.3 s at
    /// 100,000 files (about 1,000,000 stored edges); random lookups in
    /// memory cost more than the sort at 1,000,000 files. Memory while it
    /// runs: about 24 bytes per symbol and 24 per stored edge.
    pub fn for_each_file_edge(&self, f: impl FnMut(EdgeRow)) -> Result<u64> {
        // No edges: skip the scan of every symbol.
        let any: bool = self
            .conn
            .query_row("SELECT EXISTS (SELECT 1 FROM edge)", [], |r| r.get(0))
            .map_err(db_err)?;
        if !any {
            return Ok(0);
        }
        let mut owner: Vec<(i64, Option<i64>)> = Vec::new();
        {
            let mut st = self
                .conn
                .prepare("SELECT id, file FROM node WHERE kind = ?1")
                .map_err(db_err)?;
            let mut rows = st.query([NodeKind::Symbol.value()]).map_err(db_err)?;
            while let Some(r) = rows.next().map_err(db_err)? {
                owner.push((r.get(0).map_err(db_err)?, r.get(1).map_err(db_err)?));
            }
        }
        let owner = Owners::new(owner);
        let mut st = self.conn.prepare(EDGES_BY_SRC).map_err(db_err)?;
        let mut rows = st.query([]).map_err(db_err)?;
        // Rows come by source (the key's order, no sort): a cursor maps the
        // source. Then they are sorted by destination and a second cursor
        // maps that: millions of random lookups cost more than the sort.
        let mut out = Projection::default();
        let mut cursor = 0usize;
        while let Some(r) = rows.next().map_err(db_err)? {
            match owner.file_of_ascending(r.get(0).map_err(db_err)?, &mut cursor) {
                Some(s) => out.rows.push((
                    s,
                    r.get(1).map_err(db_err)?,
                    r.get(2).map_err(db_err)?,
                    r.get(3).map_err(db_err)?,
                    r.get(4).map_err(db_err)?,
                )),
                None => out.no_file += 1,
            }
        }
        out.rows.sort_unstable_by_key(|r| r.1);
        let mut cursor = 0usize;
        let mut no_file = 0u64;
        out.rows
            .retain_mut(|r| match owner.file_of_ascending(r.1, &mut cursor) {
                Some(d) => {
                    r.1 = d;
                    r.0 != d
                }
                None => {
                    no_file += 1;
                    false
                }
            });
        out.no_file += no_file;
        drop(owner);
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

    /// Direct children, by id.
    pub fn children(&self, id: NodeId) -> Result<Vec<NodeRow>> {
        self.nodes_where("WHERE parent = ?1 ORDER BY id", [id.as_i64()])
    }

    /// Symbols owned by `file`, by id.
    pub fn symbols_of(&self, file: NodeId) -> Result<Vec<NodeRow>> {
        self.nodes_where("WHERE file = ?1 AND id != ?1 ORDER BY id", [file.as_i64()])
    }

    /// Every value of one metric.
    pub fn metrics(&self, key: MetricKey) -> Result<Vec<(NodeId, f64)>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT node, value FROM metric WHERE key = ?1 ORDER BY node")
            .map_err(db_err)?;
        let rows = st
            .query_map([key.value()], |r| {
                Ok((NodeId::from_i64(r.get(0)?), r.get::<_, f64>(1)?))
            })
            .map_err(db_err)?;
        rows.map(|r| r.map_err(db_err)).collect()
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
            .prepare_cached("SELECT node FROM alias WHERE old_path = ?1")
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
                "SELECT n.id, n.path, n.flags, c.value, l.value FROM node n \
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

/// Every edge, by source: the key's order, so no sort.
const EDGES_BY_SRC: &str = "SELECT src, dst, kind, confidence, count FROM edge ORDER BY src";

/// The projected columns of `edge e` with its ends `a` and `b`, each looked
/// up by `node`'s primary key; `?1` is the symbol kind. For a few rows only
/// (see [`Store::for_each_file_edge`]).
const PROJECT: &str = "SELECT CASE WHEN a.kind = ?1 THEN a.file ELSE e.src END, \
                       CASE WHEN b.kind = ?1 THEN b.file ELSE e.dst END, \
                       e.kind, e.confidence, e.count";
const PROJECT_JOIN: &str = "LEFT JOIN node a ON a.id = e.src LEFT JOIN node b ON b.id = e.dst";

/// The edges whose stored source is `?2` or a symbol of it, projected.
fn project_from_sql() -> String {
    format!(
        "{PROJECT} FROM node s JOIN edge e ON e.src = s.id {PROJECT_JOIN} WHERE s.id = ?2 \
         UNION ALL \
         {PROJECT} FROM node s JOIN edge e ON e.src = s.id {PROJECT_JOIN} \
         WHERE s.file = ?2 AND s.kind = ?1 AND s.id != ?2"
    )
}

/// Symbol id to owning file, sorted by id.
struct Owners {
    ids: Vec<i64>,
    files: Vec<Option<i64>>,
}

impl Owners {
    fn new(mut rows: Vec<(i64, Option<i64>)>) -> Owners {
        rows.sort_unstable_by_key(|(id, _)| *id);
        let (ids, files) = rows.into_iter().unzip();
        Owners { ids, files }
    }

    /// The owning file of a symbol (`None` when it has none), or `id`
    /// itself when it is not a symbol. Ids must come in ascending order
    /// between calls with one `cursor`.
    fn file_of_ascending(&self, id: i64, cursor: &mut usize) -> Option<i64> {
        while *cursor < self.ids.len() && self.ids[*cursor] < id {
            *cursor += 1;
        }
        if self.ids.get(*cursor) == Some(&id) {
            self.files[*cursor]
        } else {
            Some(id)
        }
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
        // mix(3000) is in no table: it passes through as an unknown id.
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
        assert!(one.contains("SEARCH b USING INTEGER PRIMARY KEY"), "{one}");
        let all = plan(&st, EDGES_BY_SRC);
        assert!(!all.contains("TEMP B-TREE"), "{all}");
    }
}
