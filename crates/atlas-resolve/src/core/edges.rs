//! Resolutions to edge and site rows: one site per (source, target, kind,
//! line), one edge per (source, target, kind) with its site count and best
//! confidence, in a fixed order.

use std::cmp::Reverse;

use atlas_core::edge::CallRow;
use atlas_core::{Confidence, EdgeKind, NodeId};

use super::stats::ResolveStats;

/// One edge (SDD 18.4 `edge`). `count` is the number of its sites,
/// `confidence` the highest among them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EdgeOut {
    pub src: NodeId,
    pub dst: NodeId,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

/// One place where an edge is written (SDD 18.4 `edge_site`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SiteOut {
    pub src: NodeId,
    pub dst: NodeId,
    pub kind: EdgeKind,
    pub file: NodeId,
    /// 1-based line.
    pub line: u32,
}

/// Everything one file's references and imports resolved to. All sites are
/// in `file` and every edge's source is `file` or one of its symbols, so a
/// file owns its rows (see `atlas_graph::edges`).
///
/// `edges` are sorted by (src, dst, kind) with ids compared as the store's
/// signed integers; `sites` by (line, src, dst, kind), the same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEdges {
    pub file: NodeId,
    pub edges: Vec<EdgeOut>,
    pub sites: Vec<SiteOut>,
    /// Candidates before distinct-line aggregation, sorted by CallRow.
    pub calls: Vec<CallRow>,
    pub stats: ResolveStats,
}

/// Collects sites for one file, then sorts and groups them.
pub(crate) struct Collector {
    file: NodeId,
    calls: Vec<CallRow>,
    raw: Vec<(i64, i64, u8, u32, Confidence)>,
}

impl Collector {
    pub(crate) fn new(file: NodeId) -> Self {
        Collector {
            file,
            calls: Vec::new(),
            raw: Vec::new(),
        }
    }

    pub(crate) fn push(
        &mut self,
        src: NodeId,
        dst: NodeId,
        kind: EdgeKind,
        line: u32,
        c: Confidence,
        column: Option<u32>,
    ) {
        if kind == EdgeKind::Calls {
            self.calls.push(CallRow {
                src,
                line,
                column: column.filter(|_| line != 0),
                dst,
                confidence: c,
                projected_src: None,
            });
        }
        self.raw
            .push((src.as_i64(), dst.as_i64(), kind.value(), line, c));
    }

    pub(crate) fn finish(mut self, stats: ResolveStats) -> FileEdges {
        // Best confidence first within a site, so dedup keeps it.
        self.raw
            .sort_unstable_by_key(|&(s, d, k, l, c)| (s, d, k, l, Reverse(c)));
        self.raw.dedup_by_key(|&mut (s, d, k, l, _)| (s, d, k, l));
        let kind = |k| EdgeKind::from_value(k).expect("kind came from an EdgeKind");
        let mut edges: Vec<EdgeOut> = Vec::new();
        for &(s, d, k, _, c) in &self.raw {
            match edges.last_mut() {
                Some(e) if e.src.as_i64() == s && e.dst.as_i64() == d && e.kind.value() == k => {
                    e.count += 1;
                    e.confidence = e.confidence.max(c);
                }
                _ => edges.push(EdgeOut {
                    src: NodeId::from_i64(s),
                    dst: NodeId::from_i64(d),
                    kind: kind(k),
                    confidence: c,
                    count: 1,
                }),
            }
        }
        let mut sites: Vec<_> = self
            .raw
            .iter()
            .map(|&(s, d, k, l, _)| (l, s, d, k))
            .collect();
        sites.sort_unstable();
        let file = self.file;
        let sites = sites
            .into_iter()
            .map(|(l, s, d, k)| SiteOut {
                src: NodeId::from_i64(s),
                dst: NodeId::from_i64(d),
                kind: kind(k),
                file,
                line: l,
            })
            .collect();
        // Keep the strongest evidence for a repeated candidate at the
        // same address. Distinct targets at that address are alternatives.
        self.calls
            .sort_unstable_by_key(|r| (r.src, r.line, r.column, r.dst, Reverse(r.confidence)));
        self.calls
            .dedup_by_key(|r| (r.src, r.line, r.column, r.dst));
        FileEdges {
            file,
            calls: self.calls,
            edges,
            sites,
            stats,
        }
    }
}
