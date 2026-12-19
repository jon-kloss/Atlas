//! Immediate Calls evidence (#645). Positions describe source text,
//! never execution order. File callers stay file IDs.

use atlas_core::edge::CallRow;
use atlas_core::{AtlasError, Confidence, EdgeKind, NodeId, Result};
use rusqlite::params;

use crate::{EdgeRow, SiteRow, Store, WriteTx, db_err};

/// Candidate rows owned by one file, for index replacement and comparison.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FileCalls {
    pub content_hash: Option<[u8; 32]>,
    pub rows: Vec<CallRow>,
}

impl FileCalls {
    pub fn new(rows: Vec<CallRow>, content_hash: Option<[u8; 32]>) -> Self {
        Self {
            content_hash: content_hash.filter(|_| !rows.is_empty()),
            rows,
        }
    }
}

impl WriteTx<'_> {
    /// Replace a file's line projection and its finer Calls evidence together.
    pub fn replace_file_links(
        &mut self,
        file: NodeId,
        edges: &[EdgeRow],
        sites: &[SiteRow],
        calls: &FileCalls,
    ) -> Result<()> {
        let mut lines: Vec<_> = sites
            .iter()
            .filter(|s| s.kind == EdgeKind::Calls)
            .map(|s| (s.src, s.line, s.dst))
            .collect();
        lines.sort_unstable();
        for c in &calls.rows {
            let owner = c.edge_source();
            if lines.binary_search(&(owner, c.line, c.dst)).is_err()
                || (c.projected_src.is_some() && (c.src != file || c.column.is_some()))
                || (c.line == 0 && c.column.is_some())
            {
                return Err(AtlasError::Invalid(format!("invalid call site in {file}")));
            }
        }
        self.replace_file_edges(file, edges, sites)?;
        if calls.rows.is_empty() {
            return Ok(());
        }
        let f = self.num(file, "file")?;
        self.tx
            .prepare_cached("INSERT INTO call_revision VALUES (?1, ?2)")
            .and_then(|mut s| s.execute(params![f, calls.content_hash]))
            .map_err(db_err)?;
        let tx = self.tx;
        let mut st = tx
            .prepare_cached(
                "INSERT INTO call_site (file, src, line, byte_col, dst, confidence, projected_src) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .map_err(db_err)?;
        for c in &calls.rows {
            let src = self.num(c.src, "call source")?;
            let dst = self.num(c.dst, "call target")?;
            let col = c.column.map_or(-1, i64::from);
            let owner = c
                .projected_src
                .map(|id| self.num(id, "edge source"))
                .transpose()?;
            st.execute(params![
                f,
                src,
                c.line,
                col,
                dst,
                c.confidence.value(),
                owner
            ])
            .map_err(db_err)?;
        }
        Ok(())
    }
}

/// One target of a call. Dispatch confidence is independent of precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub dst: NodeId,
    pub confidence: Confidence,
}

/// A single invocation at a known coordinate or unsequenced evidence.
/// A file-level source equals the file ID. The byte column is zero-based.
#[derive(Debug, PartialEq, Eq)]
pub struct CallSite {
    pub file: NodeId,
    pub src: NodeId,
    pub kind: EdgeKind,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub content_hash: Option<[u8; 32]>,
    pub candidates: Vec<Candidate>,
}

impl CallSite {
    /// Exact only for this indexed revision. Before navigation supply the
    /// BLAKE3 of the current bytes and check the source line's UTF-8 boundary.
    pub fn position_for(&self, current: &[u8; 32]) -> Option<(u32, u32)> {
        if self.content_hash.as_ref()? != current {
            return None;
        }
        Some((self.line?, self.column?))
    }
}

/// A caller-supplied candidate limit is capped even for a very large symbol.
pub const MAX_CALL_ROWS: usize = 4096;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Calls {
    /// Known coordinates in source order within each caller.
    pub ordered: Vec<CallSite>,
    /// Line-only or unlocated observations. Multiplicity is unknown.
    pub unordered: Vec<CallSite>,
    /// More candidates matched. A group cut by the limit is omitted entirely.
    pub truncated: bool,
}

fn candidate_row(r: &rusqlite::Row<'_>) -> Result<CallRow> {
    let confidence = r.get(4).map_err(db_err)?;
    Ok(CallRow {
        src: NodeId::from_i64(r.get(0).map_err(db_err)?),
        projected_src: r
            .get::<_, Option<i64>>(7)
            .map_err(db_err)?
            .map(NodeId::from_i64),
        line: r.get(1).map_err(db_err)?,
        column: r.get(2).map_err(db_err)?,
        dst: NodeId::from_i64(r.get(3).map_err(db_err)?),
        confidence: Confidence::from_value(confidence)
            .ok_or_else(|| AtlasError::Store(format!("invalid call confidence {confidence}")))?,
    })
}

const SELECT: &str = "SELECT a.hash, c.line, nullif(c.byte_col, -1), b.hash, c.confidence, \
    v.content_hash, f.hash, p.hash FROM call_site c \
    CROSS JOIN node a ON a.id = c.src CROSS JOIN node b ON b.id = c.dst \
    CROSS JOIN node f ON f.id = c.file CROSS JOIN call_revision v ON v.file = c.file \
    LEFT JOIN node p ON p.id = c.projected_src ";

impl Store {
    /// Index writer's comparison read, including the original revision
    /// during a pending relink. Never re-stamp old positions with a new hash.
    pub fn file_calls(&self, file: NodeId) -> Result<FileCalls> {
        let mut st = self
            .conn
            .prepare_cached(&format!(
                "{SELECT} WHERE c.file = (SELECT id FROM node WHERE hash = ?1)"
            ))
            .map_err(db_err)?;
        let mut rows = st.query([file.as_i64()]).map_err(db_err)?;
        let mut calls = FileCalls::default();
        while let Some(r) = rows.next().map_err(db_err)? {
            calls.content_hash = r.get(5).map_err(db_err)?;
            calls.rows.push(candidate_row(r)?);
        }
        calls.rows.sort_unstable();
        Ok(calls)
    }

    /// Calls of this exact symbol or top-level file, with alternatives at
    /// the same known position grouped. The limit counts matching candidates.
    pub fn calls_from(&self, src: NodeId, min: Confidence, limit: usize) -> Result<Calls> {
        self.calls(
            "c.file = (SELECT coalesce(file, id) FROM node WHERE hash = ?1) \
             AND c.src = (SELECT id FROM node WHERE hash = ?1)",
            "c.line, c.byte_col, b.hash",
            src,
            min,
            limit,
        )
    }

    /// Incoming sites for just this target in stable caller/source order.
    /// The destination index restricts the sort to this target's incoming sites.
    pub fn calls_to(&self, dst: NodeId, min: Confidence, limit: usize) -> Result<Calls> {
        self.calls(
            "c.dst = (SELECT id FROM node WHERE hash = ?1)",
            "a.hash, c.line, c.byte_col",
            dst,
            min,
            limit,
        )
    }

    fn calls(
        &self,
        filter: &str,
        order: &str,
        id: NodeId,
        min: Confidence,
        limit: usize,
    ) -> Result<Calls> {
        let limit = limit.min(MAX_CALL_ROWS);
        let mut st = self
            .conn
            .prepare_cached(&format!(
                "{SELECT} WHERE {filter} AND c.confidence >= ?2 \
                 AND (c.projected_src IS NULL OR p.id IS NOT NULL) AND v.content_hash IS f.content_hash \
                 ORDER BY {order} LIMIT ?3"
            ))
            .map_err(db_err)?;
        let mut rows = st
            .query(params![id.as_i64(), min.value(), limit as i64 + 1])
            .map_err(db_err)?;
        let mut out = Calls::default();
        let mut count = 0;
        while let Some(r) = rows.next().map_err(db_err)? {
            let c = candidate_row(r)?;
            let file = NodeId::from_i64(r.get(6).map_err(db_err)?);
            let line = (c.line != 0).then_some(c.line);
            let positioned = c.column.is_some() && line.is_some();
            let sites = if positioned {
                &mut out.ordered
            } else {
                &mut out.unordered
            };
            let same = positioned
                && sites.last().is_some_and(|s| {
                    (s.file, s.src, s.line, s.column) == (file, c.src, line, c.column)
                });
            if count == limit {
                out.truncated = true;
                if same {
                    sites.pop();
                }
                break;
            }
            count += 1;
            let target = Candidate {
                dst: c.dst,
                confidence: c.confidence,
            };
            if let Some(last) = sites.last_mut().filter(|_| same) {
                last.candidates.push(target);
            } else {
                sites.push(CallSite {
                    file,
                    src: c.src,
                    kind: EdgeKind::Calls,
                    line,
                    column: c.column,
                    content_hash: r.get(5).map_err(db_err)?,
                    candidates: vec![target],
                });
            }
        }
        Ok(out)
    }
}
