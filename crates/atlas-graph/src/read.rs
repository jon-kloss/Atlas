//! Typed reads.

use atlas_core::{
    AtlasError, Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, ProblemKind,
    RepoPath, Result, Subkind,
};
use rusqlite::types::ValueRef;
use rusqlite::{Row, params, params_from_iter};

use crate::db_err;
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
