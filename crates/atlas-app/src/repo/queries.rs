//! The connection and tool queries (#423), built from the in-memory graph
//! (file grain) and the index store (symbol grain, code sites, unused
//! symbols). Pure functions over a [`Graph`] and an optional read-only
//! [`Store`]: no main thread, no Tauri. The types and the frame layout are in
//! `atlas_api::links`.
//!
//! Open question Q17 (an assumption, the default of the M2 interface plan):
//! a symbol has no edges in memory, so its connections are read from the
//! store, its blast radius takes the first hop from the store and later
//! hops at file grain, and paths between symbols run between their files.
//! Every answer says which grain it used.

use std::collections::{BTreeMap, HashMap, HashSet};

use atlas_api::links::{
    ConnectionGroup, DEFAULT_MAX_PATHS, Direction, DistrictCount, Grain, LinkRow, LinksMeta,
    LinksSummary, MAX_BLAST_DEPTH, MAX_LINK_ROWS, MAX_PATHS, PROVISIONAL_NOTE, PathDirection,
    UnusedLevel,
};
use atlas_api::{ApiError, ErrorCode, NodeId, NodeRef};
use atlas_core::{Confidence, MetricKey, NodeFlags, NodeKind};
use atlas_graph::memory::{Ix, SYMBOL_BIT};
use atlas_graph::query::{EdgeFilter, Scratch, district_of, files_under};
use atlas_graph::{Graph, Store};

/// One query, as the commands ask it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    /// Everything in and out of a node, every kind and confidence.
    Connections { node: atlas_core::NodeId },
    /// The code sites of one edge.
    Sites {
        src: atlas_core::NodeId,
        dst: atlas_core::NodeId,
        kind: atlas_core::EdgeKind,
    },
    /// What depends on a node, to `depth` layers.
    BlastRadius {
        node: atlas_core::NodeId,
        depth: u32,
        include_possible: bool,
    },
    /// The shortest dependency paths between two nodes, at most `max`.
    Paths {
        from: atlas_core::NodeId,
        to: atlas_core::NodeId,
        max: u32,
        include_possible: bool,
    },
    /// File cycles, or module cycles.
    Cycles {
        modules: bool,
        include_possible: bool,
    },
    /// Unused files and symbols; possibly unused ones too when asked.
    Unused { include_possible: bool },
    /// Hub files.
    Hubs { include_possible: bool },
}

impl Query {
    /// Whether the answer may need the store: symbols, sites, unused.
    #[must_use]
    pub fn wants_store(&self) -> bool {
        !matches!(self, Query::Cycles { .. } | Query::Hubs { .. })
    }
}

/// The answer: the frame's metadata and its rows, cut to
/// [`MAX_LINK_ROWS`].
pub type Answer = (LinksMeta, Vec<LinkRow>);

fn not_found(what: &str) -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        format!("no such {what} in this repository"),
    )
}

fn db(e: atlas_core::AtlasError) -> ApiError {
    ApiError::new(
        ErrorCode::Internal,
        format!("the index cannot be read: {e}"),
    )
}

fn need(store: Option<&Store>) -> Result<&Store, ApiError> {
    store.ok_or_else(|| ApiError::new(ErrorCode::NotFound, "the index cannot be read"))
}

fn filter(include_possible: bool) -> EdgeFilter {
    let f = EdgeFilter::dependencies();
    if include_possible {
        f.including_possible()
    } else {
        f
    }
}

fn lossy(p: &[u8]) -> String {
    String::from_utf8_lossy(p).into_owned()
}

/// What the rows and summaries say about one node.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Named {
    id: atlas_core::NodeId,
    kind: NodeKind,
    name: String,
    path: String,
    /// The file that owns a symbol; the node itself for a file.
    file: Option<atlas_core::NodeId>,
    line: u32,
}

impl Named {
    fn row(&self) -> LinkRow {
        LinkRow::node(
            self.id.0,
            self.kind.into(),
            self.name.clone(),
            self.path.clone(),
        )
    }

    fn node_ref(&self) -> NodeRef {
        NodeRef {
            id: NodeId::from(self.id),
            kind: self.kind.into(),
            name: self.name.clone(),
            path: (!self.path.is_empty()).then(|| self.path.clone()),
        }
    }
}

/// Looks nodes up in the graph first, then in the store (symbols that are
/// not loaded), remembering each.
struct Names<'a> {
    g: &'a Graph,
    store: Option<&'a Store>,
    seen: HashMap<atlas_core::NodeId, Option<Named>>,
}

impl<'a> Names<'a> {
    fn new(g: &'a Graph, store: Option<&'a Store>) -> Self {
        Names {
            g,
            store,
            seen: HashMap::new(),
        }
    }

    fn of_ix(g: &Graph, ix: Ix) -> Named {
        let kind = g.kind(ix);
        let file = if kind == NodeKind::File {
            Some(g.id(ix))
        } else {
            g.file(ix).map(|f| g.id(f))
        };
        Named {
            id: g.id(ix),
            kind,
            name: g.name(ix).to_owned(),
            path: lossy(g.path(ix)),
            file,
            line: g.start_line(ix),
        }
    }

    fn get(&mut self, id: atlas_core::NodeId) -> Result<Option<Named>, ApiError> {
        if let Some(n) = self.seen.get(&id) {
            return Ok(n.clone());
        }
        let found = match self.g.ix(id).filter(|&ix| self.g.is_live(ix)) {
            Some(ix) => Some(Self::of_ix(self.g, ix)),
            None => match self.store {
                Some(s) => s.node(id).map_err(db)?.map(|r| Named {
                    id: r.id,
                    kind: r.kind,
                    name: r.name,
                    path: lossy(r.path.as_bytes()),
                    file: if r.kind == NodeKind::File {
                        Some(r.id)
                    } else {
                        r.file
                    },
                    line: r.start_line,
                }),
                None => None,
            },
        };
        self.seen.insert(id, found.clone());
        Ok(found)
    }
}

/// A live structure node of the graph (not a symbol).
fn structure(g: &Graph, id: atlas_core::NodeId) -> Option<Ix> {
    g.ix(id).filter(|&ix| ix & SYMBOL_BIT == 0 && g.is_live(ix))
}

fn finish(
    mut rows: Vec<LinkRow>,
    grain: Grain,
    include_possible: bool,
    summary: LinksSummary,
) -> Answer {
    let total = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    rows.truncate(MAX_LINK_ROWS);
    (
        LinksMeta {
            total,
            grain,
            include_possible,
            summary,
        },
        rows,
    )
}

/// How many times a read the live index's writer got in the way of is tried.
pub const READ_ATTEMPTS: u32 = 6;

/// Whether `e` is SQLite saying another connection holds the file for now
/// (`SQLITE_BUSY` or `SQLITE_LOCKED`): worth another try.
fn is_busy(e: &ApiError) -> bool {
    let m = e.message.to_ascii_lowercase();
    e.code == ErrorCode::Internal && (m.contains("busy") || m.contains("locked"))
}

/// Calls `f` until it gives anything but a busy error, at most
/// [`READ_ATTEMPTS`] times, waiting 10, 20, 40, 80 and 160 ms between tries
/// (310 ms in all). The live session writes in short transactions; a reader
/// in WAL mode is normally never refused, but a checkpoint or the WAL index
/// being rebuilt can refuse one for a moment.
pub fn retry_busy<T>(mut f: impl FnMut() -> Result<T, ApiError>) -> Result<T, ApiError> {
    let mut wait = std::time::Duration::from_millis(10);
    for _ in 1..READ_ATTEMPTS {
        match f() {
            Err(e) if is_busy(&e) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            other => return other,
        }
    }
    f()
}

/// Answers `q` over `g`, opening the index at `index` read-only for the call
/// when the answer may need it (no index file: answered without one). A
/// read the live writer refuses for a moment is tried again
/// ([`retry_busy`]).
pub fn run_on_index(
    g: &Graph,
    index: Option<&std::path::Path>,
    q: &Query,
) -> Result<Answer, ApiError> {
    retry_busy(|| {
        let store = match index {
            Some(p) if q.wants_store() && p.is_file() => {
                Some(Store::open_read_only(p).map_err(db)?)
            }
            _ => None,
        };
        run(g, store.as_ref(), q)
    })
}

/// Answers `q` over `g`, reading `store` where the answer needs it.
pub fn run(g: &Graph, store: Option<&Store>, q: &Query) -> Result<Answer, ApiError> {
    match *q {
        Query::Connections { node } => connections(g, store, node),
        Query::Sites { src, dst, kind } => sites(g, store, src, dst, kind),
        Query::BlastRadius {
            node,
            depth,
            include_possible,
        } => blast(g, store, node, depth, include_possible),
        Query::Paths {
            from,
            to,
            max,
            include_possible,
        } => paths(g, store, from, to, max, include_possible),
        Query::Cycles {
            modules,
            include_possible,
        } => Ok(cycles(g, modules, include_possible)),
        Query::Unused { include_possible } => unused(g, need(store)?, include_possible),
        Query::Hubs { include_possible } => Ok(hubs(g, include_possible)),
    }
}

/// One connection before it becomes a row.
#[derive(Clone, Copy, Debug)]
struct Link {
    direction: Direction,
    other: atlas_core::NodeId,
    kind: atlas_core::EdgeKind,
    confidence: atlas_core::Confidence,
    count: u32,
}

/// Edges in and out of `node`. A file's come from memory; a container's are
/// those of the files under it that leave it, merged per other file and
/// kind (the highest confidence, the summed count); a symbol's come from the
/// store.
fn connections(
    g: &Graph,
    store: Option<&Store>,
    node: atlas_core::NodeId,
) -> Result<Answer, ApiError> {
    let mut names = Names::new(g, store);
    let me = names.get(node)?.ok_or_else(|| not_found("node"))?;
    let mut links: Vec<Link> = Vec::new();
    let grain = if let Some(ix) = structure(g, node) {
        let files = files_under(g, ix);
        let inside: HashSet<Ix> = files.iter().copied().collect();
        let mut merged: BTreeMap<(Direction, Ix, atlas_core::EdgeKind), Link> = BTreeMap::new();
        for &f in &files {
            for (direction, csr) in [(Direction::Out, &g.out), (Direction::In, &g.inc)] {
                for i in csr.row(f) {
                    let other = csr.target[i];
                    if inside.contains(&other) || other == ix || !g.is_live(other) {
                        continue;
                    }
                    let (kind, confidence, count) = (csr.kind[i], csr.confidence[i], csr.count[i]);
                    merged
                        .entry((direction, other, kind))
                        .and_modify(|l| {
                            l.confidence = l.confidence.max(confidence);
                            l.count = l.count.saturating_add(count);
                        })
                        .or_insert(Link {
                            direction,
                            other: g.id(other),
                            kind,
                            confidence,
                            count,
                        });
                }
            }
        }
        links.extend(merged.into_values());
        Grain::File
    } else {
        if me.kind != NodeKind::Symbol {
            return Err(not_found("node"));
        }
        let store = need(store)?;
        for (direction, rows) in [
            (Direction::Out, store.edges_from(node).map_err(db)?),
            (Direction::In, store.edges_to(node).map_err(db)?),
        ] {
            for e in rows {
                let other = if direction == Direction::Out {
                    e.dst
                } else {
                    e.src
                };
                if other == node {
                    continue;
                }
                links.push(Link {
                    direction,
                    other,
                    kind: e.kind,
                    confidence: e.confidence,
                    count: e.count,
                });
            }
        }
        Grain::Symbol
    };
    let mut rows = Vec::with_capacity(links.len());
    for l in links {
        let Some(other) = names.get(l.other)? else {
            continue;
        };
        let mut r = other.row();
        r.direction = Some(l.direction);
        r.edge_kind = Some(l.kind.into());
        r.confidence = Some(l.confidence.into());
        r.count = l.count;
        r.line = if other.kind == NodeKind::Symbol {
            other.line
        } else {
            0
        };
        rows.push(r);
    }
    // Out first, then kind, then confidence from highest, then the most
    // referenced, then by path and name.
    rows.sort_by(|a, b| {
        a.direction
            .cmp(&b.direction)
            .then(a.edge_kind.cmp(&b.edge_kind))
            .then(b.confidence.cmp(&a.confidence))
            .then(b.count.cmp(&a.count))
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.name.cmp(&b.name))
            .then(a.id.cmp(&b.id))
    });
    let mut groups: Vec<ConnectionGroup> = Vec::new();
    for r in &rows {
        let (Some(direction), Some(kind), Some(confidence)) =
            (r.direction, r.edge_kind, r.confidence)
        else {
            continue;
        };
        match groups.last_mut() {
            Some(gr)
                if gr.direction == direction && gr.kind == kind && gr.confidence == confidence =>
            {
                gr.nodes += 1;
                gr.references = gr.references.saturating_add(r.count);
            }
            _ => groups.push(ConnectionGroup {
                direction,
                kind,
                confidence,
                nodes: 1,
                references: r.count,
            }),
        }
    }
    Ok(finish(
        rows,
        grain,
        true,
        LinksSummary::Connections {
            node: me.node_ref(),
            groups,
        },
    ))
}

/// The ids a site search covers for one end: the node, and a file's
/// symbols.
fn with_symbols(store: &Store, n: &Named) -> Result<Vec<atlas_core::NodeId>, ApiError> {
    let mut ids = vec![n.id];
    if n.kind == NodeKind::File {
        ids.extend(
            store
                .symbols_of(n.id)
                .map_err(db)?
                .into_iter()
                .map(|s| s.id),
        );
    }
    Ok(ids)
}

/// The code sites of the edge `src` to `dst` of `kind`. The edge as stored
/// when it is (two symbols, or a file and a symbol); for an edge between
/// two files, the sites of every stored edge from the source file or its
/// symbols to the target file or its symbols.
fn sites(
    g: &Graph,
    store: Option<&Store>,
    src: atlas_core::NodeId,
    dst: atlas_core::NodeId,
    kind: atlas_core::EdgeKind,
) -> Result<Answer, ApiError> {
    let store = need(store)?;
    let mut names = Names::new(g, Some(store));
    let a = names.get(src)?.ok_or_else(|| not_found("node"))?;
    let b = names.get(dst)?.ok_or_else(|| not_found("node"))?;
    let mut found = store.sites_of(src, dst, kind).map_err(db)?;
    if a.kind == NodeKind::File || b.kind == NodeKind::File {
        let targets: HashSet<atlas_core::NodeId> = with_symbols(store, &b)?.into_iter().collect();
        for s in with_symbols(store, &a)? {
            for e in store.edges_from(s).map_err(db)? {
                if e.kind == kind && targets.contains(&e.dst) && (s, e.dst) != (src, dst) {
                    found.extend(store.sites_of(s, e.dst, kind).map_err(db)?);
                }
            }
        }
    }
    let mut at: Vec<(atlas_core::NodeId, u32)> = found.iter().map(|s| (s.file, s.line)).collect();
    at.sort_unstable_by_key(|&(f, l)| (f.0, l));
    at.dedup();
    let mut rows = Vec::with_capacity(at.len());
    for (file, line) in at {
        let Some(f) = names.get(file)? else {
            continue;
        };
        let mut r = f.row();
        r.edge_kind = Some(kind.into());
        r.line = line;
        rows.push(r);
    }
    rows.sort_by(|x, y| x.path.cmp(&y.path).then(x.line.cmp(&y.line)));
    let grain = if a.kind == NodeKind::Symbol || b.kind == NodeKind::Symbol {
        Grain::Symbol
    } else {
        Grain::File
    };
    Ok(finish(
        rows,
        grain,
        true,
        LinksSummary::Sites {
            src: NodeId::from(src),
            dst: NodeId::from(dst),
            kind: kind.into(),
        },
    ))
}

/// The file a node stands for at file grain: itself for a structure node,
/// its file for a symbol.
fn file_grain(g: &Graph, n: &Named) -> Option<Ix> {
    match n.kind {
        NodeKind::Symbol => n.file.and_then(|f| structure(g, f)),
        _ => structure(g, n.id),
    }
}

fn node_ref_of(g: &Graph, ix: Ix) -> NodeRef {
    Names::of_ix(g, ix).node_ref()
}

/// What depends on `node`, to `depth` layers (at most
/// [`MAX_BLAST_DEPTH`]). For a symbol, layer 1 is the files whose edges
/// point at the symbol (its own file left out), and the layers after it are
/// at file grain (where its own file can appear).
fn blast(
    g: &Graph,
    store: Option<&Store>,
    node: atlas_core::NodeId,
    depth: u32,
    include_possible: bool,
) -> Result<Answer, ApiError> {
    let depth = depth.min(MAX_BLAST_DEPTH);
    let f = filter(include_possible);
    let mut names = Names::new(g, store);
    let me = names.get(node)?.ok_or_else(|| not_found("node"))?;
    let mut scratch = Scratch::new();
    // (file, layer), by layer then index.
    let (found, grain): (Vec<(Ix, u32)>, Grain) = if let Some(ix) = structure(g, node) {
        let b = atlas_graph::query::blast::blast_radius(g, &[ix], depth, &f, &mut scratch);
        (
            b.nodes
                .into_iter()
                .map(|(n, d)| (n, u32::from(d)))
                .collect(),
            Grain::File,
        )
    } else if me.kind == NodeKind::Symbol {
        let store = need(store)?;
        let own = file_grain(g, &me);
        let mut first: Vec<Ix> = Vec::new();
        if depth > 0 {
            for e in store.edges_to(node).map_err(db)? {
                if e.src == node || !f.accepts(e.kind, e.confidence) {
                    continue;
                }
                let Some(src) = names.get(e.src)? else {
                    continue;
                };
                if let Some(file) = file_grain(g, &src)
                    && Some(file) != own
                    && g.kind(file) == NodeKind::File
                {
                    first.push(file);
                }
            }
        }
        first.sort_unstable();
        first.dedup();
        let rest = atlas_graph::query::blast::blast_radius(
            g,
            &first,
            depth.saturating_sub(1),
            &f,
            &mut scratch,
        );
        // The symbol's own file is no first-hop dependant (a sibling's call
        // stays inside the file), but it is one when it depends on a file
        // that depends on the symbol, at that layer.
        let mut all: Vec<(Ix, u32)> = first.iter().map(|&n| (n, 1)).collect();
        all.extend(rest.nodes.into_iter().map(|(n, d)| (n, u32::from(d) + 1)));
        (all, Grain::Symbol)
    } else {
        return Err(not_found("node"));
    };
    let mut per_depth = vec![0u32; depth as usize];
    let mut per_district: BTreeMap<Ix, u32> = BTreeMap::new();
    let mut rows = Vec::with_capacity(found.len());
    for &(n, d) in &found {
        if let Some(c) = per_depth.get_mut(d as usize - 1) {
            *c += 1;
        }
        *per_district.entry(district_of(g, n)).or_default() += 1;
        let mut r = Names::of_ix(g, n).row();
        r.depth = u8::try_from(d).unwrap_or(u8::MAX);
        rows.push(r);
    }
    while per_depth.last() == Some(&0) {
        per_depth.pop();
    }
    rows.sort_by(|a, b| a.depth.cmp(&b.depth).then_with(|| a.path.cmp(&b.path)));
    let mut districts: Vec<DistrictCount> = per_district
        .into_iter()
        .map(|(d, count)| DistrictCount {
            district: node_ref_of(g, d),
            count,
        })
        .collect();
    districts.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.district.path.cmp(&b.district.path))
    });
    Ok(finish(
        rows,
        grain,
        include_possible,
        LinksSummary::BlastRadius {
            node: me.node_ref(),
            depth,
            per_depth,
            per_district: districts,
        },
    ))
}

/// The shortest dependency paths from `from` to `to`, or from `to` to
/// `from` when there is none that way. A symbol stands for its file.
///
/// Each step row carries the confidence of the edge from the step before
/// (the strongest edge the filter accepts between the two); the first row of
/// a path has no such edge and carries the path's weakest link instead.
fn paths(
    g: &Graph,
    store: Option<&Store>,
    from: atlas_core::NodeId,
    to: atlas_core::NodeId,
    max: u32,
    include_possible: bool,
) -> Result<Answer, ApiError> {
    let max = if max == 0 {
        DEFAULT_MAX_PATHS
    } else {
        max.min(MAX_PATHS)
    } as usize;
    let mut names = Names::new(g, store);
    let a = names.get(from)?.ok_or_else(|| not_found("node"))?;
    let b = names.get(to)?.ok_or_else(|| not_found("node"))?;
    let (Some(ai), Some(bi)) = (file_grain(g, &a), file_grain(g, &b)) else {
        return Err(not_found("node"));
    };
    let f = filter(include_possible);
    if ai == bi && a.id != b.id {
        return same_file_path(store, &a, &b, include_possible);
    }
    let mut scratch = Scratch::new();
    let mut direction = PathDirection::FromTo;
    let mut found = atlas_graph::query::path::paths_between(g, ai, bi, &f, max, &mut scratch);
    if found.is_empty() {
        found = atlas_graph::query::path::paths_between(g, bi, ai, &f, max, &mut scratch);
        direction = if found.is_empty() {
            PathDirection::None
        } else {
            PathDirection::ToFrom
        };
    }
    let mut rows = Vec::new();
    for (i, p) in found.iter().enumerate() {
        // `found` runs in the direction that was found (it is reversed when
        // the answer is `toFrom`), so each step is an edge in `g.out`.
        let links: Vec<Confidence> = p
            .windows(2)
            .map(|w| step_confidence(g, &f, w[0], w[1]))
            .collect();
        let weakest = links.iter().copied().min();
        for (step, &n) in p.iter().enumerate() {
            let mut r = Names::of_ix(g, n).row();
            r.group = i as u32;
            r.count = step as u32;
            let c = if step == 0 {
                weakest
            } else {
                Some(links[step - 1])
            };
            r.confidence = c.map(Into::into);
            rows.push(r);
        }
    }
    Ok(finish(
        rows,
        Grain::File,
        include_possible,
        LinksSummary::Paths {
            from: a.node_ref(),
            to: b.node_ref(),
            direction,
            paths: found.len() as u32,
        },
    ))
}

/// The confidence of the step from `a` to `b`: the strongest edge between
/// them that `f` accepts (edges of several kinds make one step). The path
/// search walks `g.out` with the same filter, so an edge always exists; the
/// `Possible` fallback is unreachable.
fn step_confidence(g: &Graph, f: &EdgeFilter, a: Ix, b: Ix) -> Confidence {
    g.out
        .row(a)
        .filter(|&i| g.out.target[i] == b && f.accepts(g.out.kind[i], g.out.confidence[i]))
        .map(|i| g.out.confidence[i])
        .max()
        .unwrap_or(Confidence::Possible)
}

/// Two nodes in one file (a symbol and its file, or two of its symbols):
/// the file-grain search has nothing to walk, so the answer is a direct
/// dependency edge between them in the store, either way, or none. Grain
/// `symbol`.
fn same_file_path(
    store: Option<&Store>,
    a: &Named,
    b: &Named,
    include_possible: bool,
) -> Result<Answer, ApiError> {
    let store = need(store)?;
    let f = filter(include_possible);
    // The strongest accepted edge from `x` to `y`, if any.
    let linked = |x: &Named, y: &Named| -> Result<Option<Confidence>, ApiError> {
        Ok(store
            .edges_from(x.id)
            .map_err(db)?
            .iter()
            .filter(|e| e.dst == y.id && f.accepts(e.kind, e.confidence))
            .map(|e| e.confidence)
            .max())
    };
    let (direction, path, link) = if let Some(c) = linked(a, b)? {
        (PathDirection::FromTo, vec![a, b], Some(c))
    } else if let Some(c) = linked(b, a)? {
        (PathDirection::ToFrom, vec![b, a], Some(c))
    } else {
        (PathDirection::None, vec![], None)
    };
    let rows = path
        .iter()
        .enumerate()
        .map(|(step, n)| {
            let mut r = n.row();
            r.count = step as u32;
            // One link: the second row's edge, and the path's weakest link.
            r.confidence = link.map(Into::into);
            r.line = if n.kind == NodeKind::Symbol {
                n.line
            } else {
                0
            };
            r
        })
        .collect();
    Ok(finish(
        rows,
        Grain::Symbol,
        include_possible,
        LinksSummary::Paths {
            from: a.node_ref(),
            to: b.node_ref(),
            direction,
            paths: u32::from(!path.is_empty()),
        },
    ))
}

/// Every file cycle, or every module cycle, largest first. Rows are the
/// members by path; `count` is a member's place on the drawn loop.
fn cycles(g: &Graph, modules: bool, include_possible: bool) -> Answer {
    let f = filter(include_possible);
    let found = if modules {
        atlas_graph::query::cycles::module_cycles(g, &f)
    } else {
        let comps = atlas_graph::query::scc::components(g, &f);
        atlas_graph::query::cycles::file_cycles(g, &comps)
    };
    let mut rows = Vec::new();
    let mut sizes = Vec::with_capacity(found.len());
    for (i, c) in found.iter().enumerate() {
        sizes.push(c.size() as u32);
        let place: HashMap<Ix, u32> = c
            .loop_path
            .iter()
            .enumerate()
            .map(|(k, &n)| (n, k as u32 + 1))
            .collect();
        let mut members: Vec<LinkRow> = c
            .members
            .iter()
            .map(|&n| {
                let mut r = Names::of_ix(g, n).row();
                r.group = i as u32;
                r.count = place.get(&n).copied().unwrap_or(0);
                r
            })
            .collect();
        members.sort_by(|a, b| a.path.cmp(&b.path));
        rows.extend(members);
    }
    finish(
        rows,
        Grain::File,
        include_possible,
        LinksSummary::Cycles { modules, sizes },
    )
}

fn level(l: atlas_graph::query::unused::UnusedLevel) -> UnusedLevel {
    match l {
        atlas_graph::query::unused::UnusedLevel::Unused => UnusedLevel::Unused,
        atlas_graph::query::unused::UnusedLevel::PossiblyUnused => UnusedLevel::PossiblyUnused,
    }
}

/// Unused files, then unused symbols, each by path (symbols then by line),
/// computed now by the rules of `atlas_graph::query::unused`, as the
/// measure stage does, so the answer is current after a save. Possibly
/// unused ones only when `include_possible`; the summary counts both.
fn unused(g: &Graph, store: &Store, include_possible: bool) -> Result<Answer, ApiError> {
    let exported = store.files_with_exported_symbols().map_err(db)?;
    let files = atlas_graph::query::unused::unused_files(g, |f| exported.contains(&g.id(f)));
    let symbols = store.unused_symbols().map_err(db)?;
    let possibly = |l: &UnusedLevel| *l == UnusedLevel::PossiblyUnused;
    let mut counts = [0u32; 4];
    let mut file_rows = Vec::new();
    for (n, l) in files {
        let l = level(l);
        counts[usize::from(possibly(&l))] += 1;
        if possibly(&l) && !include_possible {
            continue;
        }
        let mut r = Names::of_ix(g, n).row();
        r.level = Some(l);
        r.count = g.metric(MetricKey::Loc, n).unwrap_or(0.0) as u32;
        file_rows.push(r);
    }
    file_rows.sort_by(|a, b| a.path.cmp(&b.path));
    let mut names = Names::new(g, Some(store));
    let mut sym_rows = Vec::new();
    for (id, l) in symbols {
        let l = level(l);
        counts[2 + usize::from(possibly(&l))] += 1;
        if possibly(&l) && !include_possible {
            continue;
        }
        let Some(s) = names.get(id)? else {
            continue;
        };
        let mut r = s.row();
        r.level = Some(l);
        r.line = s.line;
        sym_rows.push(r);
    }
    sym_rows.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then(a.line.cmp(&b.line))
            .then_with(|| a.name.cmp(&b.name))
    });
    file_rows.extend(sym_rows);
    Ok(finish(
        file_rows,
        Grain::Symbol,
        include_possible,
        LinksSummary::Unused {
            files: counts[0],
            possibly_unused_files: counts[1],
            symbols: counts[2],
            possibly_unused_symbols: counts[3],
            note: PROVISIONAL_NOTE.into(),
        },
    ))
}

/// The hub files, most depended on first; `count` is how many non-test
/// files depend on each directly (the number the hub rule judges).
fn hubs(g: &Graph, include_possible: bool) -> Answer {
    let f = filter(include_possible);
    // The distinct live non-test files that depend on `n`: what makes a hub.
    let dependants = |n: Ix| {
        let mut srcs: Vec<Ix> = g
            .inc
            .row(n)
            .filter(|&i| f.accepts(g.inc.kind[i], g.inc.confidence[i]))
            .map(|i| g.inc.target[i])
            .filter(|&m| {
                m != n
                    && g.is_live(m)
                    && g.kind(m) == NodeKind::File
                    && !g.flags(m).contains(NodeFlags::TEST)
            })
            .collect();
        srcs.sort_unstable();
        srcs.dedup();
        srcs.len() as u32
    };
    let mut rows: Vec<LinkRow> = atlas_graph::query::fan::hubs(g, &f)
        .into_iter()
        .map(|n| {
            let mut r = Names::of_ix(g, n).row();
            r.count = dependants(n);
            r
        })
        .collect();
    rows.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.path.cmp(&b.path)));
    let non_test_files = g
        .nodes()
        .filter(|&n| {
            n & SYMBOL_BIT == 0
                && g.is_live(n)
                && g.kind(n) == NodeKind::File
                && !g.flags(n).contains(NodeFlags::TEST)
        })
        .count() as u32;
    finish(
        rows,
        Grain::File,
        include_possible,
        LinksSummary::Hubs { non_test_files },
    )
}

#[cfg(test)]
pub(crate) mod tests;
