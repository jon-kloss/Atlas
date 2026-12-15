//! The connection and tool queries on a small fixture store with edges of
//! every kind and confidence (#423).

use atlas_api::links::{Confidence as C, Direction, EdgeKind as K, Grain, LinkRow, LinksSummary};
use atlas_core::{
    Confidence, EdgeKind, FileKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath,
    Subkind, SymbolKind,
};
use atlas_graph::{EdgeRow, Graph, Load, NodeRow, SiteRow, Store};

use super::*;

const UNIT: u64 = 1;
const MOD_A: u64 = 2;
const MOD_B: u64 = 3;
const TESTS: u64 = 4;
pub(crate) const A1: u64 = 10;
const A2: u64 = 11;
pub(crate) const B1: u64 = 12;
const B2: u64 = 13;
const T: u64 = 14;
pub(crate) const ALPHA: u64 = 100;
const BETA: u64 = 101;
const GAMMA: u64 = 102;
const DELTA: u64 = 103;
const EPSILON: u64 = 104;

fn row(id: u64, parent: Option<u64>, kind: NodeKind, name: &str, path: &str) -> NodeRow {
    NodeRow {
        id: NodeId(id),
        parent: parent.map(NodeId),
        kind,
        subkind: Subkind(0),
        name: name.to_owned(),
        path: RepoPath::try_from(path).unwrap(),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

fn file(id: u64, parent: u64, path: &str) -> NodeRow {
    let name = path.rsplit('/').next().unwrap();
    let mut r = row(id, Some(parent), NodeKind::File, name, path);
    r.subkind = Subkind::from(FileKind::Source);
    r.file = Some(NodeId(id));
    r
}

fn sym(id: u64, file: u64, path: &str, name: &str, line: u32) -> NodeRow {
    let mut r = row(id, Some(file), NodeKind::Symbol, name, path);
    r.subkind = Subkind::from(SymbolKind::Function);
    r.file = Some(NodeId(file));
    r.start_line = line;
    r.end_line = line + 2;
    r
}

fn edge(src: u64, dst: u64, kind: EdgeKind, confidence: Confidence, count: u32) -> EdgeRow {
    EdgeRow {
        src: NodeId(src),
        dst: NodeId(dst),
        kind,
        confidence,
        count,
    }
}

fn site(e: &EdgeRow, file: u64, line: u32) -> SiteRow {
    SiteRow {
        src: e.src,
        dst: e.dst,
        kind: e.kind,
        file: NodeId(file),
        line,
    }
}

/// One unit with modules `src/a` (one.rs, two.rs), `src/b` (three.rs,
/// four.rs) and `tests` (t.rs, a test file).
///
/// - one.rs imports three.rs (Exact, line 1); `alpha` calls `gamma`
///   (Resolved, twice, lines 10 and 12).
/// - two.rs: `beta` calls `alpha` (Likely), calls `epsilon` (Possible), and
///   the file reads, writes, sends, receives, loads, is configured by and
///   generates four.rs at each confidence in turn.
/// - three.rs: `gamma` inherits `alpha` (Likely) and uses the type `beta`
///   (Possible): one.rs and three.rs are a cycle.
/// - four.rs calls `beta` (Likely); `delta` has no callers, `epsilon` only a
///   Possible one.
/// - t.rs calls one.rs (Likely) and tests `alpha`.
/// - one.rs and two.rs change together (no sites).
pub(crate) fn store() -> Store {
    let mut s = Store::in_memory().unwrap();
    let mut test_file = file(T, TESTS, "tests/t.rs");
    test_file.flags = NodeFlags::TEST;
    let rows = vec![
        row(UNIT, None, NodeKind::Unit, "demo", ""),
        row(MOD_A, Some(UNIT), NodeKind::Module, "a", "src/a"),
        row(MOD_B, Some(UNIT), NodeKind::Module, "b", "src/b"),
        row(TESTS, Some(UNIT), NodeKind::Module, "tests", "tests"),
        file(A1, MOD_A, "src/a/one.rs"),
        file(A2, MOD_A, "src/a/two.rs"),
        file(B1, MOD_B, "src/b/three.rs"),
        file(B2, MOD_B, "src/b/four.rs"),
        test_file,
        sym(ALPHA, A1, "src/a/one.rs", "alpha", 3),
        sym(BETA, A2, "src/a/two.rs", "beta", 5),
        sym(GAMMA, B1, "src/b/three.rs", "gamma", 7),
        sym(DELTA, B2, "src/b/four.rs", "delta", 2),
        sym(EPSILON, B2, "src/b/four.rs", "epsilon", 9),
    ];
    let imports = edge(A1, B1, EdgeKind::Imports, Confidence::Exact, 1);
    let calls = edge(ALPHA, GAMMA, EdgeKind::Calls, Confidence::Resolved, 2);
    let a1 = (
        vec![imports, calls],
        vec![
            site(&imports, A1, 1),
            site(&calls, A1, 10),
            site(&calls, A1, 12),
        ],
    );
    let mut a2_edges = vec![
        edge(BETA, ALPHA, EdgeKind::Calls, Confidence::Likely, 1),
        edge(BETA, EPSILON, EdgeKind::Calls, Confidence::Possible, 1),
    ];
    for (i, kind) in [
        EdgeKind::Reads,
        EdgeKind::Writes,
        EdgeKind::Sends,
        EdgeKind::Receives,
        EdgeKind::Loads,
        EdgeKind::ConfiguredBy,
        EdgeKind::Generates,
    ]
    .into_iter()
    .enumerate()
    {
        let c = Confidence::from_value((i % 4) as u8).unwrap();
        a2_edges.push(edge(A2, B2, kind, c, 1));
    }
    let a2_sites: Vec<SiteRow> = a2_edges
        .iter()
        .enumerate()
        .map(|(i, e)| site(e, A2, 20 + i as u32))
        .collect();
    let b1_edges = vec![
        edge(GAMMA, ALPHA, EdgeKind::Inherits, Confidence::Likely, 1),
        edge(GAMMA, BETA, EdgeKind::UsesType, Confidence::Possible, 1),
    ];
    let b1_sites = vec![site(&b1_edges[0], B1, 7), site(&b1_edges[1], B1, 8)];
    let b2_edges = vec![edge(B2, BETA, EdgeKind::Calls, Confidence::Likely, 1)];
    let b2_sites = vec![site(&b2_edges[0], B2, 1)];
    let t_edges = vec![
        edge(T, A1, EdgeKind::Calls, Confidence::Likely, 1),
        edge(T, ALPHA, EdgeKind::Tests, Confidence::Likely, 1),
    ];
    let t_sites = vec![site(&t_edges[0], T, 2), site(&t_edges[1], T, 3)];
    s.write(|w| {
        w.upsert_nodes(&rows)?;
        w.replace_file_edges(NodeId(A1), &a1.0, &a1.1)?;
        w.replace_file_edges(NodeId(A2), &a2_edges, &a2_sites)?;
        w.replace_file_edges(NodeId(B1), &b1_edges, &b1_sites)?;
        w.replace_file_edges(NodeId(B2), &b2_edges, &b2_sites)?;
        w.replace_file_edges(NodeId(T), &t_edges, &t_sites)?;
        w.upsert_edges(&[edge(A1, A2, EdgeKind::ChangesWith, Confidence::Likely, 4)])?;
        w.set_metrics(&[(NodeId(B2), MetricKey::Loc, 40.0)])
    })
    .unwrap();
    s
}

fn graph(s: &Store) -> Graph {
    Graph::load(s, Load::Structure).unwrap()
}

fn ask(g: &Graph, s: &Store, q: Query) -> Answer {
    run(g, Some(s), &q).unwrap()
}

fn id(r: &LinkRow) -> u64 {
    r.id
}

/// (other end, direction, kind, confidence, count) per row.
fn links(rows: &[LinkRow]) -> Vec<(u64, Direction, K, C, u32)> {
    rows.iter()
        .map(|r| {
            (
                r.id,
                r.direction.unwrap(),
                r.edge_kind.unwrap(),
                r.confidence.unwrap(),
                r.count,
            )
        })
        .collect()
}

#[test]
fn a_file_has_its_edges_in_and_out_at_file_grain() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(&g, &s, Query::Connections { node: NodeId(A1) });
    assert_eq!(meta.grain, Grain::File);
    assert_eq!(meta.total as usize, rows.len());
    assert_eq!(
        links(&rows),
        vec![
            (B1, Direction::Out, K::Imports, C::Exact, 1),
            (B1, Direction::Out, K::Calls, C::Resolved, 2),
            (A2, Direction::Out, K::ChangesWith, C::Likely, 4),
            (A2, Direction::In, K::Calls, C::Likely, 1),
            (T, Direction::In, K::Calls, C::Likely, 1),
            (B1, Direction::In, K::Inherits, C::Likely, 1),
            (T, Direction::In, K::Tests, C::Likely, 1),
        ]
    );
    assert_eq!(rows[0].path, "src/b/three.rs");
    assert_eq!(rows[0].name, "three.rs");
    let LinksSummary::Connections { node, groups } = meta.summary else {
        panic!("{:?}", meta.summary)
    };
    assert_eq!(node.path.as_deref(), Some("src/a/one.rs"));
    let calls_in = groups
        .iter()
        .find(|gr| gr.direction == Direction::In && gr.kind == K::Calls)
        .unwrap();
    assert_eq!((calls_in.nodes, calls_in.references), (2, 2));
    assert_eq!(
        groups.iter().map(|gr| gr.nodes).sum::<u32>() as usize,
        rows.len()
    );
}

#[test]
fn every_kind_and_confidence_arrives() {
    let s = store();
    let g = graph(&s);
    let (_, rows) = ask(&g, &s, Query::Connections { node: NodeId(A2) });
    let to_b2: Vec<(K, C)> = rows
        .iter()
        .filter(|r| r.direction == Some(Direction::Out) && r.id == B2)
        .map(|r| (r.edge_kind.unwrap(), r.confidence.unwrap()))
        .collect();
    // By kind; beta calls epsilon (Possible), projected to four.rs.
    assert_eq!(
        to_b2,
        vec![
            (K::Calls, C::Possible),
            (K::Reads, C::Possible),
            (K::Writes, C::Likely),
            (K::Sends, C::Resolved),
            (K::Receives, C::Exact),
            (K::Loads, C::Possible),
            (K::ConfiguredBy, C::Likely),
            (K::Generates, C::Resolved),
        ]
    );
    // Together with one.rs, every kind and every confidence is in the store.
    let (_, one) = ask(&g, &s, Query::Connections { node: NodeId(A1) });
    let mut kinds: Vec<K> = rows
        .iter()
        .chain(&one)
        .filter_map(|r| r.edge_kind)
        .collect();
    kinds.sort();
    kinds.dedup();
    assert_eq!(kinds.len(), atlas_core::EdgeKind::ALL.len(), "{kinds:?}");
    let mut confidences: Vec<C> = rows.iter().filter_map(|r| r.confidence).collect();
    confidences.sort();
    confidences.dedup();
    assert_eq!(confidences, [C::Possible, C::Likely, C::Resolved, C::Exact]);
}

#[test]
fn a_symbol_has_its_edges_from_the_store_at_symbol_grain() {
    let s = store();
    for load in [Load::Structure, Load::Everything] {
        let g = Graph::load(&s, load).unwrap();
        let (meta, rows) = ask(
            &g,
            &s,
            Query::Connections {
                node: NodeId(ALPHA),
            },
        );
        assert_eq!(meta.grain, Grain::Symbol);
        assert_eq!(
            links(&rows),
            vec![
                (GAMMA, Direction::Out, K::Calls, C::Resolved, 2),
                (BETA, Direction::In, K::Calls, C::Likely, 1),
                (GAMMA, Direction::In, K::Inherits, C::Likely, 1),
                (T, Direction::In, K::Tests, C::Likely, 1),
            ],
            "{load:?}"
        );
        assert_eq!((rows[0].name.as_str(), rows[0].line), ("gamma", 7));
        assert_eq!(rows[0].path, "src/b/three.rs");
        assert_eq!(rows[0].kind, atlas_api::NodeKind::Symbol);
    }
}

#[test]
fn a_module_has_the_edges_that_leave_it_merged_per_file() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::Connections {
            node: NodeId(MOD_A),
        },
    );
    assert_eq!(meta.grain, Grain::File);
    // one.rs and two.rs are inside: their calls and changes-with stay out.
    assert!(rows.iter().all(|r| r.id != A1 && r.id != A2));
    let outs: Vec<(u64, K)> = rows
        .iter()
        .filter(|r| r.direction == Some(Direction::Out))
        .map(|r| (r.id, r.edge_kind.unwrap()))
        .collect();
    assert!(outs.contains(&(B1, K::Imports)) && outs.contains(&(B2, K::Generates)));
    let ins: Vec<(u64, K)> = rows
        .iter()
        .filter(|r| r.direction == Some(Direction::In))
        .map(|r| (r.id, r.edge_kind.unwrap()))
        .collect();
    assert_eq!(
        ins,
        vec![
            (B2, K::Calls),
            (T, K::Calls),
            (B1, K::UsesType),
            (B1, K::Inherits),
            (T, K::Tests)
        ]
    );
}

#[test]
fn unknown_nodes_are_not_found() {
    let s = store();
    let g = graph(&s);
    for q in [
        Query::Connections { node: NodeId(999) },
        Query::BlastRadius {
            node: NodeId(999),
            depth: 2,
            include_possible: false,
        },
        Query::Paths {
            from: NodeId(A1),
            to: NodeId(999),
            max: 0,
            include_possible: false,
        },
        Query::Sites {
            src: NodeId(999),
            dst: NodeId(A1),
            kind: EdgeKind::Calls,
        },
    ] {
        let e = run(&g, Some(&s), &q).unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound, "{q:?}");
    }
    // A symbol with no store to read it from.
    let e = run(
        &g,
        None,
        &Query::Connections {
            node: NodeId(ALPHA),
        },
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
}

#[test]
fn sites_of_a_file_edge_gather_its_symbol_edges() {
    let s = store();
    let g = graph(&s);
    let lines = |src, dst, kind| {
        let (meta, rows) = ask(
            &g,
            &s,
            Query::Sites {
                src: NodeId(src),
                dst: NodeId(dst),
                kind,
            },
        );
        let at: Vec<(u64, u32)> = rows.iter().map(|r| (r.id, r.line)).collect();
        (meta.grain, at)
    };
    assert_eq!(
        lines(A1, B1, EdgeKind::Calls),
        (Grain::File, vec![(A1, 10), (A1, 12)])
    );
    assert_eq!(
        lines(A1, B1, EdgeKind::Imports),
        (Grain::File, vec![(A1, 1)])
    );
    assert_eq!(
        lines(ALPHA, GAMMA, EdgeKind::Calls),
        (Grain::Symbol, vec![(A1, 10), (A1, 12)])
    );
    // A file edge into a symbol, and one with no sites at all.
    assert_eq!(
        lines(T, ALPHA, EdgeKind::Tests),
        (Grain::Symbol, vec![(T, 3)])
    );
    assert_eq!(lines(A1, A2, EdgeKind::ChangesWith), (Grain::File, vec![]));
    let (_, rows) = ask(
        &g,
        &s,
        Query::Sites {
            src: NodeId(A1),
            dst: NodeId(B1),
            kind: EdgeKind::Calls,
        },
    );
    assert_eq!(
        (rows[0].path.as_str(), rows[0].edge_kind),
        ("src/a/one.rs", Some(K::Calls))
    );
}

fn depths(rows: &[LinkRow]) -> Vec<(u64, u8)> {
    rows.iter().map(|r| (r.id, r.depth)).collect()
}

#[test]
fn blast_radius_of_a_file_by_layer() {
    let s = store();
    let g = graph(&s);
    let q = |depth, include_possible| Query::BlastRadius {
        node: NodeId(A1),
        depth,
        include_possible,
    };
    let (meta, rows) = ask(&g, &s, q(2, false));
    assert_eq!(meta.grain, Grain::File);
    // By layer, then by path.
    assert_eq!(depths(&rows), vec![(A2, 1), (B1, 1), (T, 1), (B2, 2)]);
    let LinksSummary::BlastRadius {
        per_depth,
        per_district,
        depth,
        ..
    } = meta.summary
    else {
        panic!()
    };
    assert_eq!((depth, per_depth), (2, vec![3, 1]));
    assert_eq!(per_district.len(), 1);
    assert_eq!(
        (
            per_district[0].district.name.as_str(),
            per_district[0].count
        ),
        ("demo", 4)
    );
    assert!(ask(&g, &s, q(0, false)).1.is_empty());
    assert_eq!(
        depths(&ask(&g, &s, q(1, false)).1),
        vec![(A2, 1), (B1, 1), (T, 1)]
    );
    // Depth is capped.
    let (meta, _) = ask(&g, &s, q(1000, false));
    assert!(matches!(
        meta.summary,
        LinksSummary::BlastRadius { depth: 16, .. }
    ));
}

#[test]
fn blast_radius_of_a_symbol_takes_the_first_hop_from_the_store() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::BlastRadius {
            node: NodeId(ALPHA),
            depth: 2,
            include_possible: false,
        },
    );
    assert_eq!(meta.grain, Grain::Symbol);
    // beta (two.rs) calls alpha and gamma (three.rs) inherits it; t.rs only
    // tests it (not a dependency) and calls the file, not alpha. Layer 2:
    // four.rs calls beta, and one.rs, alpha's own file, imports three.rs.
    assert_eq!(depths(&rows), vec![(A2, 1), (B1, 1), (A1, 2), (B2, 2)]);
    // A Possible edge counts only when asked: epsilon's caller.
    let (_, rows) = ask(
        &g,
        &s,
        Query::BlastRadius {
            node: NodeId(EPSILON),
            depth: 1,
            include_possible: false,
        },
    );
    assert!(rows.is_empty());
    let (meta, rows) = ask(
        &g,
        &s,
        Query::BlastRadius {
            node: NodeId(EPSILON),
            depth: 1,
            include_possible: true,
        },
    );
    assert!(meta.include_possible);
    assert_eq!(depths(&rows), vec![(A2, 1)]);
}

/// What the tools panel lights for a symbol's blast radius (#449): its
/// first hop (taken from the store, at symbol grain) at the brightest tier,
/// each later layer one tier dimmer. The app's graph holds no symbols, so a
/// symbol id lights nothing: the page sends the selection only when it is a
/// file, and here alpha's own file is lit as the layer-2 dependant it is.
#[test]
fn a_symbols_blast_radius_lights_its_first_hop_brightest() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::BlastRadius {
            node: NodeId(ALPHA),
            depth: 3,
            include_possible: false,
        },
    );
    assert_eq!(meta.grain, Grain::Symbol);
    // Only symbol edges into alpha make layer 1: one.rs's other symbols and
    // t.rs (a test edge and a call to the file) do not.
    let first: Vec<u64> = rows.iter().filter(|r| r.depth == 1).map(id).collect();
    assert_eq!(first, vec![A2, B1]);
    // As the page sends them: every row at its layer less one.
    let nodes: Vec<NodeId> = rows.iter().map(|r| NodeId(r.id)).collect();
    let tiers: Vec<u8> = rows.iter().map(|r| r.depth.saturating_sub(1)).collect();
    let (lit, missed) = crate::repo::highlight::resolve_tiered(&g, &nodes, &tiers);
    assert_eq!(missed, 0);
    assert_eq!(
        lit.iter().map(|&(n, t)| (n.0, t)).collect::<Vec<_>>(),
        // t.rs calls one.rs: layer 3.
        vec![(A1, 1), (A2, 0), (B1, 0), (B2, 1), (T, 2)]
    );
    // A file named twice keeps its brightest tier; a symbol lights nothing.
    let (lit, missed) = crate::repo::highlight::resolve_tiered(
        &g,
        &[NodeId(B2), NodeId(ALPHA), NodeId(B2)],
        &[3, 0, 1],
    );
    assert_eq!((lit, missed), (vec![(NodeId(B2), 1)], 1));
}

#[test]
fn paths_between_files_and_symbols() {
    let s = store();
    let g = graph(&s);
    let ask_paths = |from, to| {
        let (meta, rows) = ask(
            &g,
            &s,
            Query::Paths {
                from: NodeId(from),
                to: NodeId(to),
                max: 0,
                include_possible: false,
            },
        );
        let LinksSummary::Paths {
            direction, paths, ..
        } = meta.summary
        else {
            panic!()
        };
        let steps: Vec<(u32, u32, u64)> = rows.iter().map(|r| (r.group, r.count, r.id)).collect();
        (meta.grain, direction, paths, steps)
    };
    assert_eq!(
        ask_paths(T, B1),
        (
            Grain::File,
            PathDirection::FromTo,
            1,
            vec![(0, 0, T), (0, 1, A1), (0, 2, B1)]
        )
    );
    // Asked the other way round: the path found runs to from.
    let (_, direction, _, steps) = ask_paths(B1, T);
    assert_eq!(direction, PathDirection::ToFrom);
    assert_eq!(steps.first().map(|s| s.2), Some(T));
    // A symbol stands for its file; the grain says so.
    let (grain, direction, _, steps) = ask_paths(BETA, GAMMA);
    assert_eq!((grain, direction), (Grain::File, PathDirection::FromTo));
    assert_eq!(
        steps.iter().map(|s| s.2).collect::<Vec<_>>(),
        vec![A2, A1, B1]
    );
    assert_eq!(ask_paths(DELTA, T).1, PathDirection::None);
    assert_eq!(ask_paths(ALPHA, A1).3, vec![]);
}

#[test]
fn paths_carry_confidence_and_honour_possible() {
    let s = store();
    let g = graph(&s);
    let ask_paths = |from, to, include_possible| {
        let (meta, rows) = ask(
            &g,
            &s,
            Query::Paths {
                from: NodeId(from),
                to: NodeId(to),
                max: 0,
                include_possible,
            },
        );
        let LinksSummary::Paths { direction, .. } = meta.summary else {
            panic!()
        };
        let steps: Vec<(u64, Option<C>)> = rows.iter().map(|r| (r.id, r.confidence)).collect();
        (direction, meta.include_possible, steps)
    };
    // Weakest link Likely: t.rs -> one.rs (Likely) -> three.rs (Exact). The
    // first row carries the path's weakest link, the others their own edge.
    assert_eq!(
        ask_paths(T, B1, false),
        (
            PathDirection::FromTo,
            false,
            vec![
                (T, Some(C::Likely)),
                (A1, Some(C::Likely)),
                (B1, Some(C::Exact))
            ]
        )
    );
    // three.rs reaches two.rs only through a Possible edge: without the
    // toggle the answer is the other way round, with it the short path.
    let (direction, flag, steps) = ask_paths(B1, A2, false);
    assert_eq!(
        (direction, flag, steps.len()),
        (PathDirection::ToFrom, false, 3)
    );
    assert_eq!(
        ask_paths(B1, A2, true),
        (
            PathDirection::FromTo,
            true,
            vec![(B1, Some(C::Possible)), (A2, Some(C::Possible))]
        )
    );
    // Inside one file: a symbol edge, with its confidence.
    let (_, _, steps) = ask_paths(BETA, ALPHA, true);
    assert!(steps.iter().all(|s| s.1.is_some()));
}

#[test]
fn cycles_between_files_and_between_modules() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::Cycles {
            modules: false,
            include_possible: false,
        },
    );
    let LinksSummary::Cycles { modules, sizes } = meta.summary else {
        panic!()
    };
    assert_eq!((modules, sizes), (false, vec![2]));
    assert_eq!(rows.iter().map(id).collect::<Vec<_>>(), vec![A1, B1]);
    let mut places: Vec<u32> = rows.iter().map(|r| r.count).collect();
    places.sort_unstable();
    assert_eq!(places, vec![1, 2]);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::Cycles {
            modules: true,
            include_possible: false,
        },
    );
    assert!(
        matches!(meta.summary, LinksSummary::Cycles { modules: true, ref sizes } if sizes == &[2])
    );
    assert_eq!(rows.iter().map(id).collect::<Vec<_>>(), vec![MOD_A, MOD_B]);
    // Possible edges join two.rs into the file cycle.
    let (meta, _) = ask(
        &g,
        &s,
        Query::Cycles {
            modules: false,
            include_possible: true,
        },
    );
    assert!(matches!(meta.summary, LinksSummary::Cycles { ref sizes, .. } if sizes == &[4]));
}

#[test]
fn unused_files_and_symbols_are_provisional() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::Unused {
            include_possible: false,
        },
    );
    let LinksSummary::Unused {
        files,
        possibly_unused_files,
        symbols,
        possibly_unused_symbols,
        note,
    } = meta.summary
    else {
        panic!()
    };
    assert!(note.contains("provisional"));
    // four.rs: only Possible edges into it.
    assert_eq!((files, possibly_unused_files), (0, 1));
    // delta: nothing; epsilon: a Possible call.
    assert_eq!((symbols, possibly_unused_symbols), (1, 1));
    let got: Vec<(u64, Option<UnusedLevel>, u32)> =
        rows.iter().map(|r| (r.id, r.level, r.line)).collect();
    assert_eq!(got, vec![(DELTA, Some(UnusedLevel::Unused), 2)]);
    assert_eq!(rows[0].name, "delta");
    let (meta, rows) = ask(
        &g,
        &s,
        Query::Unused {
            include_possible: true,
        },
    );
    assert_eq!(meta.total, 3);
    let got: Vec<(u64, Option<UnusedLevel>, u32)> =
        rows.iter().map(|r| (r.id, r.level, r.count)).collect();
    assert_eq!(
        got,
        vec![
            (B2, Some(UnusedLevel::PossiblyUnused), 40),
            (DELTA, Some(UnusedLevel::Unused), 0),
            (EPSILON, Some(UnusedLevel::PossiblyUnused), 0),
        ]
    );
    assert_eq!(
        run(
            &g,
            None,
            &Query::Unused {
                include_possible: false
            }
        )
        .unwrap_err()
        .code,
        ErrorCode::NotFound
    );
}

#[test]
fn hubs_are_files_a_twentieth_of_the_others_depend_on() {
    let mut s = Store::in_memory().unwrap();
    let mut rows = vec![
        row(UNIT, None, NodeKind::Unit, "demo", ""),
        file(A1, UNIT, "hub.rs"),
    ];
    let mut edges = Vec::new();
    for i in 0..24u64 {
        rows.push(file(1000 + i, UNIT, &format!("f{i:02}.rs")));
        edges.push(edge(1000 + i, A1, EdgeKind::Imports, Confidence::Likely, 1));
    }
    s.write(|w| {
        w.upsert_nodes(&rows)?;
        for e in &edges {
            w.replace_file_edges(e.src, &[*e], &[site(e, e.src.0, 1)])?;
        }
        Ok(())
    })
    .unwrap();
    let g = graph(&s);
    let (meta, rows) = run(
        &g,
        None,
        &Query::Hubs {
            include_possible: false,
        },
    )
    .unwrap();
    assert_eq!(
        rows.iter().map(|r| (r.id, r.count)).collect::<Vec<_>>(),
        vec![(A1, 24)]
    );
    assert!(matches!(
        meta.summary,
        LinksSummary::Hubs { non_test_files: 25 }
    ));
    // The fixture has none.
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(
        &g,
        &s,
        Query::Hubs {
            include_possible: false,
        },
    );
    assert!(rows.is_empty());
    assert!(matches!(
        meta.summary,
        LinksSummary::Hubs { non_test_files: 4 }
    ));
}

#[test]
fn long_answers_are_cut_with_the_true_total() {
    let rows: Vec<LinkRow> = (0..MAX_LINK_ROWS as u64 + 5)
        .map(|i| LinkRow::node(i, atlas_api::NodeKind::File, String::new(), String::new()))
        .collect();
    let (meta, rows) = finish(
        rows,
        Grain::File,
        false,
        LinksSummary::Hubs { non_test_files: 0 },
    );
    assert_eq!(
        (meta.total as usize, rows.len()),
        (MAX_LINK_ROWS + 5, MAX_LINK_ROWS)
    );
}

#[test]
fn answers_survive_the_frame() {
    let s = store();
    let g = graph(&s);
    let (meta, rows) = ask(&g, &s, Query::Connections { node: NodeId(A1) });
    let bytes = atlas_api::links::encode_links(&meta, &rows).unwrap();
    assert_eq!(
        atlas_api::links::decode_links(&bytes).unwrap(),
        (meta, rows)
    );
}

#[test]
fn busy_reads_are_tried_again_and_other_errors_are_not() {
    let busy = || {
        ApiError::new(
            ErrorCode::Internal,
            "the index cannot be read: database is locked",
        )
    };
    let mut calls = 0;
    let r = retry_busy(|| {
        calls += 1;
        if calls < 3 { Err(busy()) } else { Ok(calls) }
    });
    assert_eq!(r.unwrap(), 3);
    let mut calls = 0;
    let r: Result<(), _> = retry_busy(|| {
        calls += 1;
        Err(busy())
    });
    assert!(is_busy(&r.unwrap_err()));
    assert_eq!(calls, READ_ATTEMPTS);
    let mut calls = 0;
    let r: Result<(), _> = retry_busy(|| {
        calls += 1;
        Err(ApiError::new(ErrorCode::NotFound, "no such node"))
    });
    assert_eq!((r.unwrap_err().code, calls), (ErrorCode::NotFound, 1));
}

/// The fixture written to a file, as the live session keeps the index.
fn file_store(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("index.sqlite");
    let mut f = Store::create(&path).unwrap();
    let mem = store();
    let mut nodes = Vec::new();
    mem.for_each_node(&NodeKind::ALL, |n| nodes.push(n))
        .unwrap();
    let mut edges = Vec::new();
    mem.for_each_edge(|e| edges.push(e)).unwrap();
    let mut sites = Vec::new();
    mem.for_each_site(|s| sites.push(s)).unwrap();
    f.write(|w| {
        w.upsert_nodes(&nodes)?;
        for file in [A1, A2, B1, B2, T] {
            let own: Vec<SiteRow> = sites
                .iter()
                .filter(|s| s.file == NodeId(file))
                .copied()
                .collect();
            let keys: std::collections::HashSet<_> =
                own.iter().map(|s| (s.src, s.dst, s.kind)).collect();
            let e: Vec<EdgeRow> = edges
                .iter()
                .filter(|e| keys.contains(&(e.src, e.dst, e.kind)))
                .copied()
                .collect();
            w.replace_file_edges(NodeId(file), &e, &own)?;
        }
        w.upsert_edges(&[edge(A1, A2, EdgeKind::ChangesWith, Confidence::Likely, 4)])?;
        w.set_metrics(&[(NodeId(B2), MetricKey::Loc, 40.0)])
    })
    .unwrap();
    path
}

#[test]
fn a_read_during_a_write_of_the_live_session_does_not_fail() {
    let dir = tempfile::tempdir().unwrap();
    let path = file_store(dir.path());
    let g = graph(&Store::open_read_only(&path).unwrap());
    let q = Query::Unused {
        include_possible: true,
    };
    let want = run_on_index(&g, Some(&path), &q).unwrap();
    assert_eq!(want.0.total, 3);
    // The live session holds a write transaction open (WAL: readers go on).
    let (held, release) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
    let p = path.clone();
    let writer = std::thread::spawn(move || {
        let mut w = Store::open(&p).unwrap();
        w.write(|tx| {
            tx.set_metrics(&[(NodeId(B2), MetricKey::Loc, 41.0)])?;
            held.0.send(()).unwrap();
            release.1.recv().unwrap();
            Ok(())
        })
        .unwrap();
    });
    held.1.recv().unwrap();
    assert_eq!(run_on_index(&g, Some(&path), &q).unwrap(), want);
    release.0.send(()).unwrap();
    writer.join().unwrap();
    // Another connection holds the file exclusively for a moment (what a
    // checkpoint can do): the read waits and is tried again, never refused.
    let raw = rusqlite::Connection::open(&path).unwrap();
    raw.execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE;")
        .unwrap();
    let blocked = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        raw.execute_batch("COMMIT; PRAGMA locking_mode=NORMAL; SELECT 1 FROM node LIMIT 1;")
            .unwrap();
        drop(raw);
    });
    let t = std::time::Instant::now();
    let got = run_on_index(&g, Some(&path), &q).unwrap();
    blocked.join().unwrap();
    assert_eq!(got.0.total, 3);
    assert!(
        t.elapsed() >= std::time::Duration::from_millis(50),
        "{:?}",
        t.elapsed()
    );
}

/// Times every query on a store written from the synthetic graph of
/// `atlas_graph::synth` at `ATLAS_LINK_QUERY_FILES` files (default 100,000):
/// one symbol per file, each file edge written as an edge between the two
/// files' symbols with one site. Each answer includes opening the index
/// read-only, as the app does.
#[test]
#[ignore = "measurement; run with --ignored --nocapture"]
fn measure_queries_on_a_synthetic_store() {
    use std::time::Instant;
    let files: u32 = std::env::var("ATLAS_LINK_QUERY_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100_000);
    let synth = atlas_graph::synth::synth_graph(files, 7);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    let t = Instant::now();
    let sid = |id: NodeId| NodeId(id.0 ^ 0x5a5a_5a5a_0000_0001);
    let mut rows = Vec::new();
    let mut owned: Vec<(NodeId, Vec<EdgeRow>, Vec<SiteRow>)> = Vec::new();
    for n in 0..synth.structure_len() as Ix {
        let kind = synth.kind(n);
        let id = synth.id(n);
        let mut r = row(
            id.0,
            synth.parent(n).map(|p| synth.id(p).0),
            kind,
            synth.name(n),
            &String::from_utf8_lossy(synth.path(n)),
        );
        r.flags = synth.flags(n);
        if kind == NodeKind::File {
            r.subkind = Subkind::from(FileKind::Source);
            r.file = Some(id);
            let path = String::from_utf8_lossy(synth.path(n)).into_owned();
            let s = sym(sid(id).0, id.0, &path, "f", 1);
            rows.push(r);
            rows.push(s);
            let mut e = Vec::new();
            let mut st = Vec::new();
            for i in synth.out.row(n) {
                let dst = synth.id(synth.out.target[i]);
                let er = edge(
                    sid(id).0,
                    sid(dst).0,
                    synth.out.kind[i],
                    synth.out.confidence[i],
                    1,
                );
                st.push(site(&er, id.0, 1 + e.len() as u32));
                e.push(er);
            }
            owned.push((id, e, st));
        } else {
            rows.push(r);
        }
    }
    let mut store = Store::create(&path).unwrap();
    store
        .write(|w| {
            w.upsert_nodes(&rows)?;
            for (f, e, s) in &owned {
                w.replace_file_edges(*f, e, s)?;
            }
            Ok(())
        })
        .unwrap();
    drop(store);
    let edges: usize = owned.iter().map(|o| o.1.len()).sum();
    println!(
        "store: {files} files, {edges} edges, written in {:.1} s, {:.0} MB",
        t.elapsed().as_secs_f64(),
        std::fs::metadata(&path).unwrap().len() as f64 / 1e6
    );
    let t = Instant::now();
    let g = Graph::load(&Store::open_read_only(&path).unwrap(), Load::Structure).unwrap();
    println!("graph load: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    // The most depended-on file, and a symbol of it.
    let fan = atlas_graph::query::fan::fan_in(&g, &EdgeFilter::dependencies());
    let hub = (0..g.structure_len() as Ix)
        .max_by_key(|&n| fan[n as usize])
        .unwrap();
    let leaf = (0..g.structure_len() as Ix)
        .find(|&n| g.kind(n) == NodeKind::File && !g.out.row(n).is_empty())
        .unwrap();
    let (hub_id, leaf_id) = (g.id(hub), g.id(leaf));
    let first_dst = g.id(g.out.target[g.out.row(leaf).start]);
    let first_kind = g.out.kind[g.out.row(leaf).start];
    let queries = [
        (
            "connections of the hub file",
            Query::Connections { node: hub_id },
        ),
        (
            "connections of the hub's symbol",
            Query::Connections { node: sid(hub_id) },
        ),
        (
            "sites of one file edge",
            Query::Sites {
                src: leaf_id,
                dst: first_dst,
                kind: first_kind,
            },
        ),
        (
            "blast radius of the hub, depth 3",
            Query::BlastRadius {
                node: hub_id,
                depth: 3,
                include_possible: false,
            },
        ),
        (
            "blast radius of the hub's symbol, depth 3",
            Query::BlastRadius {
                node: sid(hub_id),
                depth: 3,
                include_possible: false,
            },
        ),
        (
            "paths leaf to hub",
            Query::Paths {
                from: leaf_id,
                to: hub_id,
                max: 0,
                include_possible: false,
            },
        ),
        (
            "file cycles",
            Query::Cycles {
                modules: false,
                include_possible: false,
            },
        ),
        (
            "module cycles",
            Query::Cycles {
                modules: true,
                include_possible: false,
            },
        ),
        (
            "unused, with possibly unused",
            Query::Unused {
                include_possible: true,
            },
        ),
        (
            "hubs",
            Query::Hubs {
                include_possible: false,
            },
        ),
    ];
    let s = Store::open_read_only(&path).unwrap();
    let t = Instant::now();
    let unused_symbols = s.unused_symbols().unwrap().len();
    println!(
        "of which Store::unused_symbols: {:.0} ms, {unused_symbols} symbols",
        t.elapsed().as_secs_f64() * 1e3
    );
    drop(s);
    for (name, q) in queries {
        let mut times = Vec::new();
        let mut total = 0;
        for _ in 0..3 {
            let t = Instant::now();
            let (meta, _) = run_on_index(&g, Some(&path), &q).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1e3);
            total = meta.total;
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{name}: median {:.1} ms (min {:.1}, max {:.1}), {total} rows",
            times[1], times[0], times[2]
        );
    }
}

#[test]
fn two_symbols_of_one_file_are_linked_by_their_own_edge() {
    let mut s = Store::in_memory().unwrap();
    let rows = vec![
        row(UNIT, None, NodeKind::Unit, "demo", ""),
        file(A1, UNIT, "a.rs"),
        sym(ALPHA, A1, "a.rs", "foo", 1),
        sym(BETA, A1, "a.rs", "bar", 5),
        sym(GAMMA, A1, "a.rs", "baz", 9),
    ];
    let call = edge(ALPHA, BETA, EdgeKind::Calls, Confidence::Resolved, 1);
    s.write(|w| {
        w.upsert_nodes(&rows)?;
        w.replace_file_edges(NodeId(A1), &[call], &[site(&call, A1, 2)])
    })
    .unwrap();
    let g = graph(&s);
    let paths = |from, to| {
        let (meta, rows) = ask(
            &g,
            &s,
            Query::Paths {
                from: NodeId(from),
                to: NodeId(to),
                max: 0,
                include_possible: false,
            },
        );
        let LinksSummary::Paths {
            direction, paths, ..
        } = meta.summary
        else {
            panic!()
        };
        let steps: Vec<(u32, u64)> = rows.iter().map(|r| (r.count, r.id)).collect();
        (meta.grain, direction, paths, steps)
    };
    assert_eq!(
        paths(ALPHA, BETA),
        (
            Grain::Symbol,
            PathDirection::FromTo,
            1,
            vec![(0, ALPHA), (1, BETA)]
        )
    );
    assert_eq!(
        paths(BETA, ALPHA),
        (
            Grain::Symbol,
            PathDirection::ToFrom,
            1,
            vec![(0, ALPHA), (1, BETA)]
        )
    );
    assert_eq!(paths(ALPHA, GAMMA).1, PathDirection::None);
}

#[test]
fn a_hub_counts_its_non_test_dependants() {
    let mut s = Store::in_memory().unwrap();
    let mut rows = vec![
        row(UNIT, None, NodeKind::Unit, "demo", ""),
        file(A1, UNIT, "hub.rs"),
    ];
    let mut edges = Vec::new();
    for i in 0..30u64 {
        let mut f = file(1000 + i, UNIT, &format!("f{i:02}.rs"));
        if i >= 22 {
            f.flags = NodeFlags::TEST;
        }
        rows.push(f);
        edges.push(edge(1000 + i, A1, EdgeKind::Imports, Confidence::Likely, 1));
    }
    s.write(|w| {
        w.upsert_nodes(&rows)?;
        for e in &edges {
            w.replace_file_edges(e.src, &[*e], &[site(e, e.src.0, 1)])?;
        }
        Ok(())
    })
    .unwrap();
    let g = graph(&s);
    let (meta, rows) = run(
        &g,
        None,
        &Query::Hubs {
            include_possible: false,
        },
    )
    .unwrap();
    // 22 non-test dependants of 23 non-test files; the 8 tests do not count.
    assert_eq!(
        rows.iter().map(|r| (r.id, r.count)).collect::<Vec<_>>(),
        vec![(A1, 22)]
    );
    assert!(matches!(
        meta.summary,
        LinksSummary::Hubs { non_test_files: 23 }
    ));
}
