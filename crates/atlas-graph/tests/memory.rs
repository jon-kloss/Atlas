//! The in-memory graph: round trip, CSR, determinism, symbol blocks, apply.

use atlas_core::{
    Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind,
    SymbolKind,
};
use std::collections::BTreeMap;

use atlas_graph::{EdgeDelta, EdgeRow, FileEdge, Graph, GraphChange, Ix, Load, NodeRow, Store};

fn p(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn node(id: u64, parent: Option<u64>, kind: NodeKind, name: &str, path: &str) -> NodeRow {
    NodeRow {
        id: NodeId(id),
        parent: parent.map(NodeId),
        kind,
        subkind: Subkind(0),
        name: name.to_owned(),
        path: p(path),
        file: None,
        start_line: 0,
        end_line: 0,
        lang: Lang::Rust,
        flags: NodeFlags::EMPTY,
        content_hash: None,
    }
}

/// A node written only so rows can name it, deleted again by the caller:
/// a number the store no longer holds (story #385).
fn gone(id: u64) -> NodeRow {
    node(id, None, NodeKind::Module, "gone", &format!("gone{id:x}"))
}

struct Tree {
    rows: Vec<NodeRow>,
    files: Vec<u64>,
    modules: Vec<u64>,
    units: Vec<u64>,
}

/// root region, units, modules of 20 files, files, symbols (every third one
/// nested in the previous).
fn tree(files: usize, syms: usize, seed: u64) -> Tree {
    let id = |tag: u64, n: u64| mix(seed ^ mix(tag << 56 ^ n));
    let mut t = Tree {
        rows: vec![],
        files: vec![],
        modules: vec![],
        units: vec![],
    };
    let root = id(1, 0);
    t.rows.push(node(root, None, NodeKind::Region, "", ""));
    for f in 0..files as u64 {
        let (m, u) = (f / 20, f / 2000);
        if f % 2000 == 0 {
            let uid = id(2, u);
            t.units.push(uid);
            t.rows.push(node(
                uid,
                Some(root),
                NodeKind::Unit,
                &format!("u{u}"),
                &format!("u{u}"),
            ));
        }
        if f % 20 == 0 {
            let mid = id(3, m);
            t.modules.push(mid);
            t.rows.push(node(
                mid,
                Some(id(2, u)),
                NodeKind::Module,
                &format!("m{m}"),
                &format!("u{u}/m{m}"),
            ));
        }
        let fid = id(4, f);
        let path = format!("u{u}/m{m}/f{f}.rs");
        let mut r = node(
            fid,
            Some(id(3, m)),
            NodeKind::File,
            &format!("f{f}.rs"),
            &path,
        );
        r.subkind = Subkind(0);
        r.file = Some(NodeId(fid));
        r.end_line = 100 + f as u32;
        r.flags = if f % 7 == 0 {
            NodeFlags::TEST
        } else {
            NodeFlags::EMPTY
        };
        r.content_hash = Some([f as u8; 32]);
        t.rows.push(r);
        t.files.push(fid);
        for s in 0..syms as u64 {
            let sid = id(5, f * 1000 + s);
            let parent = if s % 3 == 2 {
                id(5, f * 1000 + s - 1)
            } else {
                fid
            };
            let mut r = node(
                sid,
                Some(parent),
                NodeKind::Symbol,
                &format!("sym{s}"),
                &path,
            );
            r.subkind = Subkind::from(SymbolKind::Function);
            r.file = Some(NodeId(fid));
            r.start_line = s as u32 * 3 + 1;
            r.end_line = s as u32 * 3 + 3;
            t.rows.push(r);
        }
    }
    t
}

fn store_of(t: &Tree) -> Store {
    let mut st = Store::in_memory().unwrap();
    st.write(|w| {
        w.upsert_nodes(&t.rows)?;
        let m: Vec<_> = t
            .files
            .iter()
            .enumerate()
            .flat_map(|(i, f)| {
                let f = NodeId(*f);
                let mut v = vec![
                    (f, MetricKey::Loc, 10.0 + i as f64),
                    (f, MetricKey::Bytes, 20_000_000.0 + i as f64),
                    (
                        f,
                        MetricKey::FirstCommitTime,
                        1_700_000_000.0 + i as f64 * 0.5,
                    ),
                ];
                if i % 3 == 0 {
                    v.push((f, MetricKey::SymbolCount, 4.0));
                }
                v
            })
            .collect();
        w.set_metrics(&m)
    })
    .unwrap();
    st
}

fn edges_of(t: &Tree, n: usize, seed: u64) -> Vec<EdgeRow> {
    let mut v = std::collections::BTreeMap::new();
    for i in 0..n as u64 {
        let a = t.files[(mix(seed ^ i) % t.files.len() as u64) as usize];
        let b = t.files[(mix(seed ^ !i) % t.files.len() as u64) as usize];
        let kind = EdgeKind::ALL[(mix(i) % 4) as usize];
        v.insert(
            (a, b, kind),
            EdgeRow {
                src: NodeId(a),
                dst: NodeId(b),
                kind,
                confidence: Confidence::ALL[(mix(i + 9) % 4) as usize],
                count: 1 + (mix(i + 5) % 50) as u32,
            },
        );
    }
    v.into_values().collect()
}

#[test]
fn round_trip_50k_nodes() {
    let t = tree(4_400, 11, 1);
    assert!(t.rows.len() >= 50_000, "{}", t.rows.len());
    let st = store_of(&t);
    let g = Graph::load(&st, Load::Everything).unwrap();
    let mut seen = 0;
    st.for_each_node(&[], |r| {
        seen += 1;
        let n = g.ix(r.id).unwrap_or_else(|| panic!("missing {:?}", r.id));
        assert_eq!(g.id(n), r.id);
        assert_eq!(g.parent(n).map(|x| g.id(x)), r.parent);
        assert_eq!(g.kind(n), r.kind);
        assert_eq!(g.subkind(n), r.subkind);
        assert_eq!(g.name(n), r.name);
        assert_eq!(g.path(n), r.path.as_bytes());
        assert_eq!(g.file(n).map(|x| g.id(x)), r.file);
        assert_eq!((g.start_line(n), g.end_line(n)), (r.start_line, r.end_line));
        assert_eq!(g.lang(n), r.lang);
        assert_eq!(g.flags(n), r.flags);
        if r.kind != NodeKind::Symbol {
            let kids: Vec<NodeId> = g.children(n).iter().map(|c| g.id(*c)).collect();
            let want: Vec<NodeId> = st
                .children(r.id)
                .unwrap()
                .into_iter()
                .filter(|c| c.kind != NodeKind::Symbol)
                .map(|c| c.id)
                .collect();
            assert_eq!(kids, want);
        }
    })
    .unwrap();
    assert_eq!(seen, t.rows.len());
    assert_eq!(g.live_count() + g.symbol_count(), seen);
    // Symbols of a file, by file.
    let f = g.ix(NodeId(t.files[5])).unwrap();
    let got: Vec<NodeId> = g.symbols_of(f).unwrap().map(|s| g.id(s)).collect();
    let want: Vec<NodeId> = st
        .symbols_of(NodeId(t.files[5]))
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(got, want);
    // Children of a symbol are not tracked.
    assert!(
        g.children(g.symbols_of(f).unwrap().next().unwrap())
            .is_empty()
    );
}

#[test]
fn unicode_and_non_utf8_paths_round_trip() {
    let mut st = Store::in_memory().unwrap();
    let mut a = node(10, None, NodeKind::Region, "", "");
    a.name = String::new();
    let mut b = node(
        11,
        Some(10),
        NodeKind::File,
        "naïve — ファイル.rs",
        "naïve — ファイル.rs",
    );
    b.file = Some(NodeId(11));
    let mut c = node(12, Some(10), NodeKind::File, "x", "");
    c.path = RepoPath::from_bytes(vec![b'a', 0xff, b'b']).unwrap();
    st.write(|w| w.upsert_nodes(&[a, b.clone(), c.clone()]))
        .unwrap();
    let g = Graph::load(&st, Load::Structure).unwrap();
    let nb = g.ix(NodeId(11)).unwrap();
    assert_eq!(g.name(nb), b.name);
    assert_eq!(g.path(nb), b.path.as_bytes());
    assert_eq!(g.path(g.ix(NodeId(12)).unwrap()), c.path.as_bytes());
    assert_eq!(g.roots().count(), 1);
}

#[test]
fn csr_forward_and_backward_agree() {
    let t = tree(300, 2, 2);
    let mut st = store_of(&t);
    let edges = edges_of(&t, 4_000, 3);
    st.write(|w| w.upsert_edges(&edges)).unwrap();
    // An edge to a symbol of the same file is inside the file: left out,
    // not counted. An edge to a node the store does not hold is counted.
    let sym = t.rows.iter().find(|r| r.kind == NodeKind::Symbol).unwrap();
    assert_eq!(sym.file, Some(NodeId(t.files[0])));
    st.write(|w| {
        w.upsert_nodes(&[gone(0x5eed)])?;
        w.upsert_edges(&[
            EdgeRow {
                src: NodeId(t.files[0]),
                dst: sym.id,
                kind: EdgeKind::Calls,
                confidence: Confidence::Exact,
                count: 1,
            },
            EdgeRow {
                src: NodeId(t.files[0]),
                dst: NodeId(0x5eed),
                kind: EdgeKind::Calls,
                confidence: Confidence::Exact,
                count: 1,
            },
        ])?;
        w.delete_nodes(&[NodeId(0x5eed)])
    })
    .unwrap();
    let g = Graph::load(&st, Load::Structure).unwrap();
    assert_eq!(g.dropped_edges(), 1);
    // A file's edge to itself is inside the file too.
    let edges: Vec<EdgeRow> = edges.into_iter().filter(|e| e.src != e.dst).collect();
    assert_eq!(g.out.len(), edges.len());
    assert_eq!(g.inc.len(), edges.len());
    assert_eq!(g.out.offsets.len(), g.structure_len() + 1);
    for e in &edges {
        let (s, d) = (g.ix(e.src).unwrap(), g.ix(e.dst).unwrap());
        let has = |csr: &atlas_graph::memory::Csr, row: Ix, other: Ix| {
            csr.row(row).any(|i| {
                csr.target[i] == other
                    && csr.kind[i] == e.kind
                    && csr.confidence[i] == e.confidence
                    && csr.count[i] == e.count
            })
        };
        assert!(has(&g.out, s, d), "{e:?} missing from out");
        assert!(has(&g.inc, d, s), "{e:?} missing from inc");
    }
    // Rows are ordered by (target id, kind).
    for csr in [&g.out, &g.inc] {
        for n in 0..g.structure_len() as Ix {
            let keys: Vec<_> = csr
                .row(n)
                .map(|i| (g.id(csr.target[i]).as_i64(), csr.kind[i]))
                .collect();
            assert!(keys.windows(2).all(|w| w[0] < w[1]), "row {n} not ordered");
        }
    }
}

#[test]
fn csr_does_not_depend_on_row_order() {
    let t = tree(200, 0, 4);
    let edges = edges_of(&t, 1_500, 5);
    let mut forward = store_of(&t);
    forward.write(|w| w.upsert_edges(&edges)).unwrap();
    let mut backward = store_of(&t);
    let mut rev = edges.clone();
    rev.reverse();
    for chunk in rev.chunks(7) {
        backward.write(|w| w.upsert_edges(chunk)).unwrap();
    }
    assert_eq!(
        Graph::load(&forward, Load::Structure).unwrap(),
        Graph::load(&backward, Load::Structure).unwrap()
    );
}

#[test]
fn empty_edge_table_gives_empty_rows() {
    let t = tree(50, 1, 6);
    let g = Graph::load(&store_of(&t), Load::Structure).unwrap();
    assert!(g.out.is_empty() && g.inc.is_empty());
    assert_eq!(g.out.offsets, vec![0; g.structure_len() + 1]);
    assert_eq!(g.inc.offsets.len(), g.structure_len() + 1);
    assert!(g.out.row(3).is_empty());
    assert_eq!(g.dropped_edges(), 0);
}

#[test]
fn loading_twice_gives_identical_arrays() {
    let t = tree(500, 5, 7);
    let mut st = store_of(&t);
    st.write(|w| w.upsert_edges(&edges_of(&t, 800, 8))).unwrap();
    for what in [Load::Structure, Load::Everything] {
        let a = Graph::load(&st, what).unwrap();
        let b = Graph::load(&st, what).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.heap_bytes(), b.heap_bytes());
    }
}

#[test]
fn metrics_keep_precision_and_absence() {
    let t = tree(100, 0, 9);
    let g = Graph::load(&store_of(&t), Load::Structure).unwrap();
    let f = |i: usize| g.ix(NodeId(t.files[i])).unwrap();
    assert_eq!(
        g.metric(MetricKey::FirstCommitTime, f(3)),
        Some(1_700_000_001.5)
    );
    assert_eq!(g.metric(MetricKey::Bytes, f(3)), Some(20_000_003.0));
    assert_eq!(g.metric(MetricKey::Loc, f(3)), Some(13.0));
    assert_eq!(g.metric(MetricKey::SymbolCount, f(3)), Some(4.0));
    assert_eq!(g.metric(MetricKey::SymbolCount, f(4)), None);
    assert_eq!(g.metric(MetricKey::ParseErrorCount, f(4)), None);
    assert_eq!(g.metric(MetricKey::Loc, g.roots().next().unwrap()), None);
    assert!(g.metric_column(MetricKey::FirstErrorLine).is_none());
}

#[test]
fn symbol_blocks_load_and_unload() {
    let t = tree(60, 6, 10);
    let st = store_of(&t);
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    let base = g.heap_bytes();
    let structure = g.structure().clone();
    let by_ids: Vec<_> = g.nodes().collect();
    assert_eq!(g.symbol_count(), 0);

    let m0 = g.ix(NodeId(t.modules[0])).unwrap();
    let m1 = g.ix(NodeId(t.modules[1])).unwrap();
    let m2 = g.ix(NodeId(t.modules[2])).unwrap();
    g.load_symbols(&st, m0).unwrap();
    let after0 = g.heap_bytes();
    assert!(after0 > base);
    g.load_symbols(&st, m1).unwrap();
    g.load_symbols(&st, m2).unwrap();
    assert_eq!(g.symbol_count(), 60 * 6);
    // Loading again is a no-op.
    let full = g.heap_bytes();
    g.load_symbols(&st, m1).unwrap();
    assert_eq!(g.heap_bytes(), full);

    // Drop the middle block: the others still resolve, parents too.
    g.unload_symbols(m1);
    assert_eq!(g.symbol_count(), 40 * 6);
    for fid in &t.files[..20] {
        let f = g.ix(NodeId(*fid)).unwrap();
        for s in g.symbols_of(f).unwrap() {
            assert_eq!(g.ix(g.id(s)), Some(s));
            assert_eq!(g.file(s), Some(f));
            let parent = g.parent(s).unwrap();
            assert!(parent == f || g.id(parent) != g.id(s));
            assert!(g.name(s).starts_with("sym"));
        }
    }
    let f20 = g.ix(NodeId(t.files[20])).unwrap();
    assert!(g.symbols_of(f20).is_none());
    let f40 = g.ix(NodeId(t.files[40])).unwrap();
    let got: Vec<NodeId> = g.symbols_of(f40).unwrap().map(|s| g.id(s)).collect();
    let want: Vec<NodeId> = st
        .symbols_of(NodeId(t.files[40]))
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(got, want);
    // Parents match the store, nested ones included.
    let rows = st.symbols_of(NodeId(t.files[40])).unwrap();
    assert!(rows.iter().any(|r| r.parent != r.file));
    for r in &rows {
        let s = g.ix(r.id).unwrap();
        assert_eq!(g.parent(s).map(|x| g.id(x)), r.parent);
    }

    g.unload_symbols(m0);
    g.unload_symbols(m2);
    assert_eq!(g.heap_bytes(), base);
    assert_eq!(g.symbol_count(), 0);
    assert_eq!(g.structure(), &structure);
    assert_eq!(g.nodes().collect::<Vec<_>>(), by_ids);

    // Overlapping loads: a region load then a module inside it.
    let root = g.roots().next().unwrap();
    g.load_symbols(&st, m0).unwrap();
    g.load_symbols(&st, root).unwrap();
    assert_eq!(g.symbol_count(), 60 * 6);
    g.unload_symbols(root);
    assert_eq!(g.symbol_count(), 20 * 6);
    g.unload_symbols(m0);
    assert_eq!(g.heap_bytes(), base);
}

#[test]
fn everything_equals_structure_plus_blocks() {
    let t = tree(70, 3, 11);
    let st = store_of(&t);
    let all = Graph::load(&st, Load::Everything).unwrap();
    assert_eq!(all.symbol_count(), 70 * 3);
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    let root = g.roots().next().unwrap();
    g.load_symbols(&st, root).unwrap();
    assert_eq!(g, all);
    g.unload_symbols(root);
    assert_eq!(g, Graph::load(&st, Load::Structure).unwrap());
}

#[test]
fn load_rejects_dangling_parent() {
    let mut st = Store::in_memory().unwrap();
    // The store refuses a parent it does not hold...
    let refused = st.write(|w| w.upsert_nodes(&[node(5, Some(99), NodeKind::File, "a", "a")]));
    assert!(refused.is_err());
    assert_eq!(st.counts().unwrap().nodes, 0);
    // ...and one deleted under its child is an error when read.
    st.write(|w| {
        w.upsert_nodes(&[
            node(99, None, NodeKind::Module, "m", "m"),
            node(5, Some(99), NodeKind::File, "a", "m/a"),
        ])
    })
    .unwrap();
    st.raw_connection()
        .execute("DELETE FROM node WHERE hash = 99", [])
        .unwrap();
    assert!(Graph::load(&st, Load::Structure).is_err());
    // The plain read (the cold run's and the updater's, which repair the
    // store) gives the row with no parent.
    let mut rows = Vec::new();
    st.for_each_node(&[], |r| rows.push(r)).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].parent, None);
}

// ---- apply ----

type View = Vec<String>;

/// Everything about the graph keyed by id, so graphs whose indexes differ
/// can be compared.
fn view(g: &Graph) -> View {
    let ids = |l: &[Ix]| {
        l.iter()
            .map(|c| format!("{:x}", g.id(*c).0))
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    for n in g.nodes() {
        let edges = |csr: &atlas_graph::memory::Csr| {
            csr.row(n)
                .map(|i| {
                    format!(
                        "{:x}/{:?}/{:?}/{}",
                        g.id(csr.target[i]).0,
                        csr.kind[i],
                        csr.confidence[i],
                        csr.count[i]
                    )
                })
                .collect::<Vec<_>>()
        };
        let metrics: Vec<_> = MetricKey::ALL
            .iter()
            .map(|k| g.metric(*k, n).map(f64::to_bits))
            .collect();
        let syms = g.symbols_of(n).map(|it| {
            it.map(|s| {
                format!(
                    "{:x}<{:?}<{:?}<{}<{}-{}",
                    g.id(s).0,
                    g.parent(s).map(|x| g.id(x).0),
                    g.file(s).map(|x| g.id(x).0),
                    g.name(s),
                    g.start_line(s),
                    g.end_line(s)
                )
            })
            .collect::<Vec<_>>()
        });
        out.push(format!(
            "{:x} p={:?} {:?} {:?} {} {:?} f={:?} {}-{} {:?} {:?} kids={:?} out={:?} in={:?} m={:?} syms={:?}",
            g.id(n).0,
            g.parent(n).map(|x| g.id(x).0),
            g.kind(n),
            g.subkind(n),
            g.name(n),
            g.path(n),
            g.file(n).map(|x| g.id(x).0),
            g.start_line(n),
            g.end_line(n),
            g.lang(n),
            g.flags(n),
            ids(g.children(n)),
            edges(&g.out),
            edges(&g.inc),
            metrics,
            syms
        ));
    }
    out
}

fn assert_same(a: &Graph, b: &Graph) {
    let (va, vb) = (view(a), view(b));
    for (x, y) in va.iter().zip(&vb) {
        assert_eq!(x, y);
    }
    assert_eq!(va.len(), vb.len());
}

fn commit(st: &mut Store, c: &GraphChange) {
    // Edges of removed nodes go first: once a node is deleted its number
    // can no longer be found from its id.
    for n in &c.removed {
        st.raw_connection()
            .execute(
                "DELETE FROM edge WHERE src = (SELECT id FROM node WHERE hash = ?1) \
                 OR dst = (SELECT id FROM node WHERE hash = ?1)",
                [n.as_i64()],
            )
            .unwrap();
    }
    st.write(|w| {
        w.delete_nodes(&c.removed)?;
        w.upsert_nodes(&c.upserted)?;
        for (f, rows) in &c.symbols {
            w.delete_symbols_of(*f)?;
            w.upsert_nodes(rows)?;
        }
        let set: Vec<_> = c
            .metrics
            .iter()
            .filter_map(|(n, k, v)| v.map(|v| (*n, *k, v)))
            .collect();
        w.set_metrics(&set)
    })
    .unwrap();
    for (n, k, v) in &c.metrics {
        if v.is_none() {
            st.raw_connection()
                .execute(
                    "DELETE FROM metric WHERE node = (SELECT id FROM node WHERE hash = ?1) AND key = ?2",
                    rusqlite_params(n.as_i64(), k.value()),
                )
                .unwrap();
        }
    }
}

fn rusqlite_params(a: i64, b: u16) -> [i64; 2] {
    [a, i64::from(b)]
}

fn sym_rows(file: &NodeRow, tag: u64, n: u64) -> Vec<NodeRow> {
    (0..n)
        .map(|i| {
            let mut r = node(
                mix(tag ^ i),
                Some(if i % 2 == 1 {
                    mix(tag ^ (i - 1))
                } else {
                    file.id.0
                }),
                NodeKind::Symbol,
                &format!("new{i}"),
                std::str::from_utf8(file.path.as_bytes()).unwrap(),
            );
            r.file = Some(file.id);
            r.start_line = i as u32 + 1;
            r.end_line = i as u32 + 2;
            r
        })
        .collect()
}

#[test]
fn apply_matches_a_full_reload() {
    let t = tree(130, 4, 12);
    let mut st = store_of(&t);
    st.write(|w| w.upsert_edges(&edges_of(&t, 900, 13)))
        .unwrap();
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    let m0 = g.ix(NodeId(t.modules[0])).unwrap();
    g.load_symbols(&st, m0).unwrap();

    let row = |id: u64| t.rows.iter().find(|r| r.id.0 == id).unwrap().clone();
    // F in the loaded block: update and new symbols. G in an unloaded module
    // goes away. H takes a new place under another module. A new module and
    // file appear.
    let mut f = row(t.files[2]);
    f.end_line = 999;
    f.name = "renamed.rs".into();
    let g_old = row(t.files[70]);
    let mut h = node(
        mix(0xabc),
        Some(t.modules[4]),
        NodeKind::File,
        "h.rs",
        "u0/m4/h.rs",
    );
    h.file = Some(h.id);
    let nm = node(
        mix(0xdef),
        Some(t.units[0]),
        NodeKind::Module,
        "newmod",
        "u0/newmod",
    );
    let mut nf = node(
        mix(0x123),
        Some(nm.id.0),
        NodeKind::File,
        "nf.rs",
        "u0/newmod/nf.rs",
    );
    nf.file = Some(nf.id);
    let change = GraphChange {
        removed: vec![g_old.id],
        upserted: vec![f.clone(), h.clone(), nf.clone(), nm],
        symbols: vec![
            (f.id, sym_rows(&f, 1 << 40, 5)),
            (h.id, sym_rows(&h, 2 << 40, 2)),
            (g_old.id, vec![]),
        ][..2]
            .to_vec(),
        metrics: vec![
            (f.id, MetricKey::Loc, Some(5.5)),
            (h.id, MetricKey::FirstCommitTime, Some(1_800_000_000.25)),
            (NodeId(t.files[3]), MetricKey::Loc, None),
        ],
    };
    let before_len = g.structure_len();
    g.apply(&change).unwrap();
    commit(&mut st, &change);

    let mut fresh = Graph::load(&st, Load::Structure).unwrap();
    let fm0 = fresh.ix(NodeId(t.modules[0])).unwrap();
    fresh.load_symbols(&st, fm0).unwrap();
    assert_same(&g, &fresh);
    // A removed slot is reused; one new node still had to grow the arrays.
    assert_eq!(g.structure_len(), before_len + 2);
    assert!(g.ix(g_old.id).is_none());
    // Loading the unloaded block now reads H's symbols from the store.
    let m4 = g.ix(NodeId(t.modules[4])).unwrap();
    g.load_symbols(&st, m4).unwrap();
    let fm4 = fresh.ix(NodeId(t.modules[4])).unwrap();
    fresh.load_symbols(&st, fm4).unwrap();
    assert_same(&g, &fresh);
    // And the loaded symbols can be replaced and emptied again.
    let change2 = GraphChange {
        symbols: vec![(f.id, vec![]), (h.id, sym_rows(&h, 3 << 40, 3))],
        removed: vec![nf.id],
        ..GraphChange::default()
    };
    g.apply(&change2).unwrap();
    commit(&mut st, &change2);
    let mut fresh = Graph::load(&st, Load::Structure).unwrap();
    for m in [t.modules[0], t.modules[4]] {
        let ix = fresh.ix(NodeId(m)).unwrap();
        fresh.load_symbols(&st, ix).unwrap();
    }
    assert_same(&g, &fresh);
}

#[test]
fn apply_that_fails_changes_nothing() {
    let t = tree(40, 2, 14);
    let st = store_of(&t);
    let mut g = Graph::load(&st, Load::Everything).unwrap();
    let before = g.clone();
    let good = node(1, Some(t.modules[0]), NodeKind::File, "ok", "ok");
    let orphan = node(2, Some(0xdead), NodeKind::File, "bad", "bad");
    let bad = [
        GraphChange {
            upserted: vec![good.clone(), orphan],
            ..Default::default()
        },
        GraphChange {
            removed: vec![NodeId(0xfeed)],
            ..Default::default()
        },
        // A module with files cannot go without them.
        GraphChange {
            removed: vec![NodeId(t.modules[0])],
            ..Default::default()
        },
        GraphChange {
            upserted: vec![node(3, Some(t.modules[0]), NodeKind::Symbol, "s", "s")],
            ..Default::default()
        },
        GraphChange {
            removed: vec![NodeId(t.files[0])],
            symbols: vec![(NodeId(t.files[0]), vec![])],
            metrics: vec![(NodeId(0xbeef), MetricKey::Loc, Some(1.0))],
            ..Default::default()
        },
    ];
    for c in &bad {
        assert!(g.apply(c).is_err(), "{c:?}");
        assert_eq!(g, before);
    }
    // Removing a module together with its children works.
    let kids: Vec<NodeId> = t.files[..20].iter().map(|f| NodeId(*f)).collect();
    let mut removed = kids.clone();
    removed.push(NodeId(t.modules[0]));
    g.apply(&GraphChange {
        removed,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(g.symbol_count(), 20 * 2);
    assert_eq!(g.live_count(), t.rows.len() - 40 * 2 - 21);
}

// ---- file-grain edges (story #297) ----

fn e(src: u64, dst: u64, kind: EdgeKind, confidence: Confidence, count: u32) -> EdgeRow {
    EdgeRow {
        src: NodeId(src),
        dst: NodeId(dst),
        kind,
        confidence,
        count,
    }
}

/// The symbols of each file of `t`, in tree order.
fn symbols_by_file(t: &Tree) -> BTreeMap<u64, Vec<u64>> {
    let mut m: BTreeMap<u64, Vec<u64>> = t.files.iter().map(|f| (*f, vec![])).collect();
    for r in t.rows.iter().filter(|r| r.kind == NodeKind::Symbol) {
        m.get_mut(&r.file.unwrap().0).unwrap().push(r.id.0);
    }
    m
}

/// A file and its symbols: the ends an edge owned by that file starts at.
fn ends(syms: &BTreeMap<u64, Vec<u64>>, f: u64) -> Vec<u64> {
    let mut v = vec![f];
    v.extend_from_slice(&syms[&f]);
    v
}

/// Random symbol-grain edges owned by `f` (each starts at `f` or one of its
/// symbols, and ends at any file or symbol, its own included).
fn owned_edges(
    t: &Tree,
    syms: &BTreeMap<u64, Vec<u64>>,
    f: u64,
    n: u64,
    seed: u64,
) -> Vec<EdgeRow> {
    let from = ends(syms, f);
    let mut v = BTreeMap::new();
    for i in 0..n {
        let r = |k: u64| mix(seed ^ mix(i << 8 ^ k));
        let src = from[(r(1) % from.len() as u64) as usize];
        let g = t.files[(r(2) % t.files.len() as u64) as usize];
        let to = ends(syms, g);
        let dst = to[(r(3) % to.len() as u64) as usize];
        let kind = EdgeKind::ALL[(r(4) % 4) as usize];
        let edge = e(
            src,
            dst,
            kind,
            Confidence::ALL[(r(5) % 4) as usize],
            1 + (r(6) % 5) as u32,
        );
        v.insert((src, dst, kind), edge);
    }
    v.into_values().collect()
}

/// Replace the edges owned by `f` in the store.
fn rewrite(st: &mut Store, syms: &BTreeMap<u64, Vec<u64>>, f: u64, edges: &[EdgeRow]) {
    for src in ends(syms, f) {
        st.raw_connection()
            .execute(
                "DELETE FROM edge WHERE src = (SELECT id FROM node WHERE hash = ?1)",
                [NodeId(src).as_i64()],
            )
            .unwrap();
    }
    st.write(|w| w.upsert_edges(edges)).unwrap();
}

fn current(st: &Store, syms: &BTreeMap<u64, Vec<u64>>, f: u64) -> Vec<EdgeRow> {
    ends(syms, f)
        .into_iter()
        .flat_map(|s| st.edges_from(NodeId(s)).unwrap())
        .collect()
}

fn delta_of(st: &Store, files: &[u64]) -> EdgeDelta {
    EdgeDelta {
        files: files
            .iter()
            .map(|f| (NodeId(*f), st.file_edges_from(NodeId(*f)).unwrap()))
            .collect(),
    }
}

#[test]
fn symbol_edges_project_to_one_file_edge() {
    let t = tree(4, 3, 31);
    let syms = symbols_by_file(&t);
    let (a, b, c) = (t.files[0], t.files[1], t.files[2]);
    let (a0, a1, b0, c0, c1) = (
        syms[&a][0],
        syms[&a][1],
        syms[&b][0],
        syms[&c][0],
        syms[&c][1],
    );
    let mut st = store_of(&t);
    st.write(|w| {
        w.upsert_edges(&[
            // Two calls from A's symbols into B's: one A -> B call edge.
            e(a0, b0, EdgeKind::Calls, Confidence::Resolved, 2),
            e(a1, b0, EdgeKind::Calls, Confidence::Possible, 3),
            // A file-level import and a symbol-to-file use, other kinds.
            e(a, b, EdgeKind::Imports, Confidence::Exact, 1),
            e(a0, b, EdgeKind::UsesType, Confidence::Likely, 4),
            // Inside A: left out.
            e(a0, a1, EdgeKind::Calls, Confidence::Exact, 7),
            e(a1, a, EdgeKind::UsesType, Confidence::Exact, 1),
            // C -> B only through Possible edges stays Possible.
            e(c0, b0, EdgeKind::Calls, Confidence::Possible, 1),
            e(c1, b0, EdgeKind::Calls, Confidence::Possible, 1),
        ])
    })
    .unwrap();

    let mut got = Vec::new();
    let dropped = st.for_each_file_edge(|r| got.push(r)).unwrap();
    assert_eq!(dropped, 0);
    let mut want = vec![
        e(a, b, EdgeKind::Imports, Confidence::Exact, 1),
        e(a, b, EdgeKind::Calls, Confidence::Resolved, 5),
        e(a, b, EdgeKind::UsesType, Confidence::Likely, 4),
        e(c, b, EdgeKind::Calls, Confidence::Possible, 2),
    ];
    want.sort_by_key(|r| (r.src.as_i64(), r.dst.as_i64(), r.kind));
    assert_eq!(got, want);
    // One source at a time gives the same rows.
    for f in [a, b, c, t.files[3]] {
        let one: Vec<FileEdge> = want
            .iter()
            .filter(|r| r.src.0 == f)
            .map(|r| FileEdge::from(*r))
            .collect();
        assert_eq!(st.file_edges_from(NodeId(f)).unwrap(), one, "{f:x}");
    }

    let g = Graph::load(&st, Load::Structure).unwrap();
    assert_eq!(g.dropped_edges(), 0);
    let (ga, gb, gc) = (
        g.ix(NodeId(a)).unwrap(),
        g.ix(NodeId(b)).unwrap(),
        g.ix(NodeId(c)).unwrap(),
    );
    let row = |csr: &atlas_graph::memory::Csr, n: Ix| {
        csr.row(n)
            .map(|i| {
                (
                    g.id(csr.target[i]).0,
                    csr.kind[i],
                    csr.confidence[i],
                    csr.count[i],
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        row(&g.out, ga),
        vec![
            (b, EdgeKind::Imports, Confidence::Exact, 1),
            (b, EdgeKind::Calls, Confidence::Resolved, 5),
            (b, EdgeKind::UsesType, Confidence::Likely, 4),
        ]
    );
    assert_eq!(
        row(&g.out, gc),
        vec![(b, EdgeKind::Calls, Confidence::Possible, 2)]
    );
    assert_eq!(row(&g.inc, gb).len(), 4);
    assert!(row(&g.inc, ga).is_empty());
    assert_eq!(g.out.len(), 4);
    // Loading is deterministic.
    assert_eq!(g, Graph::load(&st, Load::Structure).unwrap());
    let all = Graph::load(&st, Load::Everything).unwrap();
    assert_eq!((&all.out, &all.inc), (&g.out, &g.inc));
}

#[test]
fn an_end_in_no_file_is_dropped_and_counted() {
    let t = tree(3, 1, 32);
    let mut st = store_of(&t);
    let mut loose = node(0x1005e, Some(t.files[1]), NodeKind::Symbol, "loose", "x");
    loose.file = None;
    st.write(|w| {
        w.upsert_nodes(&[loose.clone(), gone(0x0b5e55ed)])?;
        w.upsert_edges(&[
            e(
                t.files[0],
                loose.id.0,
                EdgeKind::Calls,
                Confidence::Exact,
                1,
            ),
            e(
                loose.id.0,
                t.files[2],
                EdgeKind::Calls,
                Confidence::Exact,
                1,
            ),
            e(
                t.files[0],
                0x0b5e55ed,
                EdgeKind::Imports,
                Confidence::Exact,
                1,
            ),
            e(
                t.files[0],
                t.files[2],
                EdgeKind::Imports,
                Confidence::Exact,
                1,
            ),
        ])?;
        w.delete_nodes(&[NodeId(0x0b5e55ed)])
    })
    .unwrap();
    // Both ends of the loose symbol and the number no longer stored.
    let mut n = 0;
    assert_eq!(st.for_each_file_edge(|_| n += 1).unwrap(), 3);
    assert_eq!(n, 1);
    let g = Graph::load(&st, Load::Structure).unwrap();
    assert_eq!(g.dropped_edges(), 3);
    assert_eq!(g.out.len(), 1);
}

#[test]
fn apply_edges_named_cases_match_a_fresh_load() {
    let t = tree(40, 3, 33);
    let syms = symbols_by_file(&t);
    let mut st = store_of(&t);
    // Every file but the last five owns some edges.
    for (i, f) in t.files[..35].iter().enumerate() {
        let edges = owned_edges(&t, &syms, *f, 6, 100 + i as u64);
        rewrite(&mut st, &syms, *f, &edges);
    }
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    assert!(g.out.len() > 100);
    let check = |g: &mut Graph, st: &Store, files: &[u64], what: &str| {
        g.apply_edges(&delta_of(st, files)).unwrap();
        assert_eq!(*g, Graph::load(st, Load::Structure).unwrap(), "{what}");
    };
    let f0 = t.files[0];
    let (b, b0) = (t.files[20], syms[&t.files[20]][0]);

    // Added.
    let mut v = current(&st, &syms, f0);
    v.push(e(
        syms[&f0][1],
        b0,
        EdgeKind::Inherits,
        Confidence::Likely,
        1,
    ));
    rewrite(&mut st, &syms, f0, &v);
    check(&mut g, &st, &[f0], "added");
    // Changed confidence (and nothing else).
    let added = (NodeId(syms[&f0][1]), NodeId(b0), EdgeKind::Inherits);
    let mut v = current(&st, &syms, f0);
    let x = v
        .iter_mut()
        .find(|x| (x.src, x.dst, x.kind) == added)
        .unwrap();
    x.confidence = Confidence::Exact;
    rewrite(&mut st, &syms, f0, &v);
    check(&mut g, &st, &[f0], "confidence");
    let fi = g.ix(NodeId(f0)).unwrap();
    let bi = g.ix(NodeId(b)).unwrap();
    assert!(g.out.row(fi).any(|i| g.out.target[i] == bi
        && g.out.kind[i] == EdgeKind::Inherits
        && g.out.confidence[i] == Confidence::Exact));
    // Removed.
    let mut v = current(&st, &syms, f0);
    v.retain(|x| (x.src, x.dst, x.kind) != added);
    rewrite(&mut st, &syms, f0, &v);
    check(&mut g, &st, &[f0], "removed");
    // All removed.
    rewrite(&mut st, &syms, f0, &[]);
    check(&mut g, &st, &[f0], "all removed");
    assert!(g.out.row(fi).is_empty());
    // A file with no edges gains its first.
    let quiet = t.files[38];
    assert!(g.out.row(g.ix(NodeId(quiet)).unwrap()).is_empty());
    rewrite(
        &mut st,
        &syms,
        quiet,
        &[e(
            syms[&quiet][0],
            b0,
            EdgeKind::Calls,
            Confidence::Resolved,
            1,
        )],
    );
    check(&mut g, &st, &[quiet], "first edge");
    assert_eq!(g.out.row(g.ix(NodeId(quiet)).unwrap()).len(), 1);
    // Three files at once, one of them a hub's own row.
    let three = [t.files[3], b, t.files[39]];
    for (i, f) in three.iter().enumerate() {
        let edges = owned_edges(&t, &syms, *f, 9, 900 + i as u64);
        rewrite(&mut st, &syms, *f, &edges);
    }
    check(&mut g, &st, &three, "three files");
    // An empty delta and an unchanged file change nothing.
    let before = g.clone();
    g.apply_edges(&EdgeDelta::default()).unwrap();
    g.apply_edges(&delta_of(&st, &[t.files[5]])).unwrap();
    assert_eq!(g, before);
}

#[test]
fn apply_edges_random_rounds_match_a_fresh_load() {
    let t = tree(60, 3, 34);
    let syms = symbols_by_file(&t);
    let mut st = store_of(&t);
    for (i, f) in t.files.iter().enumerate().filter(|(i, _)| i % 4 != 3) {
        let edges = owned_edges(&t, &syms, *f, 1 + (i % 9) as u64, 200 + i as u64);
        rewrite(&mut st, &syms, *f, &edges);
    }
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    let mut seed = 0x297u64;
    for round in 0..300u64 {
        seed = mix(seed);
        let k = 1 + (seed % 3) as usize;
        let mut files: Vec<u64> = (0..k)
            .map(|j| t.files[(mix(seed ^ j as u64) % t.files.len() as u64) as usize])
            .collect();
        files.sort_unstable();
        files.dedup();
        for (j, f) in files.iter().enumerate() {
            let r = mix(seed ^ 0xf00 ^ j as u64);
            let mut v = current(&st, &syms, *f);
            match r % 4 {
                // Drop one.
                0 if !v.is_empty() => {
                    v.remove((r >> 8) as usize % v.len());
                }
                // Change a confidence and a count.
                1 if !v.is_empty() => {
                    let n = v.len();
                    let x = &mut v[(r >> 8) as usize % n];
                    x.confidence = Confidence::ALL[(r >> 20) as usize % 4];
                    x.count = 1 + (r >> 30) as u32 % 9;
                }
                // Start over with new ones (possibly none).
                2 => v = owned_edges(&t, &syms, *f, (r >> 8) % 8, r),
                // Add a few.
                _ => {
                    let mut add = owned_edges(&t, &syms, *f, 3, r);
                    add.retain(|a| {
                        !v.iter()
                            .any(|x| (x.src, x.dst, x.kind) == (a.src, a.dst, a.kind))
                    });
                    v.extend(add);
                }
            }
            rewrite(&mut st, &syms, *f, &v);
        }
        g.apply_edges(&delta_of(&st, &files)).unwrap();
        assert_eq!(
            g,
            Graph::load(&st, Load::Structure).unwrap(),
            "round {round}"
        );
    }
}

#[test]
fn apply_edges_that_fails_changes_nothing() {
    let t = tree(10, 1, 35);
    let syms = symbols_by_file(&t);
    let mut st = store_of(&t);
    for f in &t.files {
        let edges = owned_edges(&t, &syms, *f, 4, *f);
        rewrite(&mut st, &syms, *f, &edges);
    }
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    let before = g.clone();
    let fe = |dst: u64, kind| FileEdge {
        dst: NodeId(dst),
        kind,
        confidence: Confidence::Exact,
        count: 1,
    };
    let (a, b) = (t.files[0], t.files[1]);
    let bad = [
        // Unknown source, a symbol as source.
        vec![(NodeId(0xdead), vec![])],
        vec![(NodeId(syms[&a][0]), vec![])],
        // To itself.
        vec![(NodeId(a), vec![fe(a, EdgeKind::Calls)])],
        // Twice.
        vec![(
            NodeId(a),
            vec![fe(b, EdgeKind::Calls), fe(b, EdgeKind::Calls)],
        )],
        vec![
            (NodeId(b), vec![]),
            (NodeId(a), vec![]),
            (NodeId(b), vec![]),
        ],
        // A good entry first does not get applied.
        vec![(NodeId(a), vec![]), (NodeId(0xdead), vec![])],
    ];
    for files in bad {
        let d = EdgeDelta { files };
        assert!(g.apply_edges(&d).is_err(), "{d:?}");
        assert_eq!(g, before);
    }
}

#[test]
fn apply_edges_leaves_out_a_dangling_destination_like_a_load() {
    let t = tree(10, 2, 37);
    let syms = symbols_by_file(&t);
    let mut st = store_of(&t);
    for f in &t.files {
        let edges = owned_edges(&t, &syms, *f, 4, *f ^ 1);
        rewrite(&mut st, &syms, *f, &edges);
    }
    let a = t.files[0];
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    assert_eq!(g.dropped_edges(), 0);
    // A save of A leaves an edge to an id the store does not hold (a
    // deleted symbol) and one to a symbol of another file.
    let mut v = current(&st, &syms, a);
    st.write(|w| w.upsert_nodes(&[gone(0xdead_5ec7)])).unwrap();
    v.push(e(a, 0xdead_5ec7, EdgeKind::Calls, Confidence::Likely, 1));
    v.push(e(
        syms[&a][0],
        syms[&t.files[3]][1],
        EdgeKind::UsesType,
        Confidence::Exact,
        2,
    ));
    rewrite(&mut st, &syms, a, &v);
    st.write(|w| w.delete_nodes(&[NodeId(0xdead_5ec7)]))
        .unwrap();
    // The store leaves out an end it no longer holds, as a load does.
    let delta = delta_of(&st, &[a]);
    assert!(!delta.files[0].1.iter().any(|x| x.dst.0 == 0xdead_5ec7));
    g.apply_edges(&delta).unwrap();
    let fresh = Graph::load(&st, Load::Structure).unwrap();
    assert_eq!(fresh.dropped_edges(), 1);
    assert_eq!((&g.out, &g.inc), (&fresh.out, &fresh.inc));
    // Symbols and unknown ids are never a destination in the rows.
    assert!(
        g.out
            .target
            .iter()
            .all(|t| g.is_live(*t) && t & atlas_graph::memory::SYMBOL_BIT == 0)
    );
}

#[test]
fn removed_file_loses_its_edges_both_ways() {
    let t = tree(30, 2, 36);
    let syms = symbols_by_file(&t);
    let mut st = store_of(&t);
    for (i, f) in t.files.iter().enumerate() {
        let edges = owned_edges(&t, &syms, *f, 12, 300 + i as u64);
        rewrite(&mut st, &syms, *f, &edges);
    }
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    // The file with the most incoming edges.
    let victim = *t
        .files
        .iter()
        .max_by_key(|f| g.inc.row(g.ix(NodeId(**f)).unwrap()).len())
        .unwrap();
    let vi = g.ix(NodeId(victim)).unwrap();
    assert!(!g.inc.row(vi).is_empty() && !g.out.row(vi).is_empty());
    let change = GraphChange {
        removed: vec![NodeId(victim)],
        ..Default::default()
    };
    g.apply(&change).unwrap();
    // The store as the indexer leaves it: the file, its symbols and every
    // edge with an end in either are gone.
    for s in ends(&syms, victim) {
        st.raw_connection()
            .execute(
                "DELETE FROM edge WHERE src = (SELECT id FROM node WHERE hash = ?1) OR dst = (SELECT id FROM node WHERE hash = ?1)",
                [NodeId(s).as_i64()],
            )
            .unwrap();
    }
    st.write(|w| {
        w.delete_symbols_of(NodeId(victim))?;
        w.delete_nodes(&[NodeId(victim)])
    })
    .unwrap();
    commit(&mut st, &change);
    assert!(g.out.row(vi).is_empty() && g.inc.row(vi).is_empty());
    assert!(!g.out.target.contains(&vi) && !g.inc.target.contains(&vi));
    let fresh = Graph::load(&st, Load::Structure).unwrap();
    assert_same(&g, &fresh);
    assert_eq!(g.out.len(), fresh.out.len());
    assert_eq!(g.dropped_edges(), 0);
    assert_eq!(fresh.dropped_edges(), 0);

    // A new file after the removal (it takes the freed slot) and a patch
    // that points at it.
    let m = t.rows.iter().find(|r| r.id.0 == t.modules[0]).unwrap();
    let mut nf = node(0x2970, Some(m.id.0), NodeKind::File, "n.rs", "u0/m0/n.rs");
    nf.file = Some(nf.id);
    let add = GraphChange {
        upserted: vec![nf.clone()],
        ..Default::default()
    };
    g.apply(&add).unwrap();
    commit(&mut st, &add);
    let from = t.files[1];
    let mut v = current(&st, &syms, from);
    v.push(e(
        syms[&from][0],
        nf.id.0,
        EdgeKind::Calls,
        Confidence::Resolved,
        2,
    ));
    rewrite(&mut st, &syms, from, &v);
    rewrite(
        &mut st,
        &BTreeMap::from([(nf.id.0, vec![])]),
        nf.id.0,
        &[e(nf.id.0, from, EdgeKind::Imports, Confidence::Exact, 1)],
    );
    g.apply_edges(&delta_of(&st, &[from, nf.id.0])).unwrap();
    assert_same(&g, &Graph::load(&st, Load::Structure).unwrap());
}

// ---- measurements (ignored; run with --release --nocapture) ----

fn wide_tree(files: usize) -> Tree {
    // A shallower, wider tree than `tree`: 50 files per directory.
    let mut t = tree(0, 0, 1);
    let root = t.rows[0].id.0;
    for f in 0..files as u64 {
        let d = f / 50;
        if f % 50 == 0 {
            t.rows.push(node(
                mix(d + 10_000_000_000),
                Some(root),
                NodeKind::Module,
                &format!("dir{d}"),
                &format!("src/dir{d}"),
            ));
        }
        let fid = mix(f);
        let mut r = node(
            fid,
            Some(mix(d + 10_000_000_000)),
            NodeKind::File,
            &format!("file_{f}.c"),
            &format!("src/dir{d}/file_{f}.c"),
        );
        r.file = Some(NodeId(fid));
        t.rows.push(r);
        t.files.push(fid);
    }
    t
}

fn measure(files: usize) -> (std::time::Duration, usize, usize) {
    let t = wide_tree(files);
    let mut st = Store::in_memory().unwrap();
    st.write(|w| {
        w.upsert_nodes(&t.rows)?;
        let m: Vec<_> = t
            .files
            .iter()
            .flat_map(|f| {
                [
                    (NodeId(*f), MetricKey::Loc, 100.0),
                    (NodeId(*f), MetricKey::Bytes, 4000.0),
                    (NodeId(*f), MetricKey::TotalLines, 120.0),
                    (NodeId(*f), MetricKey::FirstCommitTime, 1.6e9),
                ]
            })
            .collect();
        w.set_metrics(&m)
    })
    .unwrap();
    let start = std::time::Instant::now();
    let g = Graph::load(&st, Load::Structure).unwrap();
    let took = start.elapsed();
    (took, g.heap_bytes(), g.live_count())
}

#[test]
#[ignore = "measurement"]
fn structure_load_100k_files() {
    let (took, bytes, n) = measure(100_000);
    println!(
        "100,000 files ({n} nodes, 4 metrics each): load {took:?}, heap {} MB",
        bytes / 1_000_000
    );
    assert!(took.as_millis() < 200, "{took:?}");
}

#[test]
#[ignore = "measurement"]
fn structure_heap_1m_files() {
    let (took, bytes, n) = measure(1_000_000);
    println!(
        "1,000,000 files ({n} nodes, 4 metrics each): load {took:?}, heap {} MB",
        bytes / 1_000_000
    );
    assert!(bytes < 200_000_000, "{bytes}");
}

/// A store for the edge measurements: `wide_tree(files)` with three symbols
/// per file, and symbol-grain edges giving 8 file-grain edges per file on
/// average. Distribution (an assumption, like `synth.rs`): each file has
/// `d` distinct target files, `d` uniform in 0..=16; a target is in the same
/// directory of 50 files with chance 70 %, else any file; the pair has one
/// kind (Imports 60 %, Calls 30 %, UsesType 10 %) and comes from 1 to 3
/// stored edges (Imports file to file; the others from a symbol or the file
/// to a symbol or the file), confidence uniform over the four.
fn edge_store(files: usize, dir: &std::path::Path) -> (Store, Tree, u64) {
    let mut t = wide_tree(files);
    let mut syms: Vec<[u64; 3]> = Vec::with_capacity(files);
    let mut rows = Vec::with_capacity(files * 3);
    for (i, f) in t.files.iter().enumerate() {
        let path = format!("src/dir{}/file_{i}.c", i / 50);
        let ids = [0u64, 1, 2].map(|k| mix(0x5000_0000_0000 ^ (i as u64) << 2 ^ k));
        for (k, id) in ids.iter().enumerate() {
            let mut r = node(*id, Some(*f), NodeKind::Symbol, &format!("s{k}"), &path);
            r.file = Some(NodeId(*f));
            r.start_line = k as u32 * 10 + 1;
            r.end_line = k as u32 * 10 + 9;
            rows.push(r);
        }
        syms.push(ids);
        if i % 50_000 == 49_999 {
            eprint!(".");
        }
    }
    let mut st = Store::create(&dir.join("edges.sqlite")).unwrap();
    st.write(|w| {
        w.upsert_nodes(&t.rows)?;
        w.upsert_nodes(&rows)
    })
    .unwrap();
    t.rows.clear();
    let n = files as u64;
    let mut stored = 0u64;
    let mut batch: Vec<EdgeRow> = Vec::new();
    for i in 0..n {
        let r = |k: u64| mix(i << 16 ^ k ^ 0x297);
        let d = r(0) % 17;
        let dir_start = i / 50 * 50;
        let dir_len = (n - dir_start).min(50);
        let mut targets: Vec<u64> = Vec::new();
        for j in 0..d {
            let x = r(1 + j * 8);
            let tgt = if x % 100 < 70 {
                dir_start + (x >> 8) % dir_len
            } else {
                (x >> 8) % n
            };
            if tgt != i && !targets.contains(&tgt) {
                targets.push(tgt);
            }
        }
        for (j, &tgt) in targets.iter().enumerate() {
            let x = r(1000 + j as u64);
            let kind = match x % 10 {
                0..=5 => EdgeKind::Imports,
                6..=8 => EdgeKind::Calls,
                _ => EdgeKind::UsesType,
            };
            let ends_of = |f: u64| {
                let s = syms[f as usize];
                [t.files[f as usize], s[0], s[1], s[2]]
            };
            let (a, b) = (ends_of(i), ends_of(tgt));
            let copies = if kind == EdgeKind::Imports {
                1
            } else {
                1 + (x >> 8) % 3
            };
            for c in 0..copies {
                let y = mix(x ^ c);
                let (src, dst) = if kind == EdgeKind::Imports {
                    (a[0], b[0])
                } else {
                    // Distinct (src, dst) per copy: src end c, dst end by y.
                    (a[(c + 1) as usize % 4], b[(y % 4) as usize])
                };
                batch.push(e(
                    src,
                    dst,
                    kind,
                    Confidence::ALL[((y >> 8) % 4) as usize],
                    1 + ((y >> 16) % 4) as u32,
                ));
            }
        }
        if batch.len() > 200_000 || i == n - 1 {
            stored += batch.len() as u64;
            st.write(|w| w.upsert_edges(&batch)).unwrap();
            batch.clear();
        }
    }
    eprintln!();
    (st, t, stored)
}

fn median(v: &mut [std::time::Duration]) -> std::time::Duration {
    v.sort_unstable();
    v[v.len() / 2]
}

fn measure_edges(files: usize) {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let (st, t, stored) = edge_store(files, dir.path());
    let built = start.elapsed();
    // Reopen, as a warm start does: closing checkpoints the write-ahead log.
    drop(st);
    let st = Store::open(&dir.path().join("edges.sqlite")).unwrap();

    let start = Instant::now();
    let mut projected = 0u64;
    st.for_each_file_edge(|_| projected += 1).unwrap();
    let projection = start.elapsed();

    let start = Instant::now();
    let mut g = Graph::load(&st, Load::Structure).unwrap();
    let load = start.elapsed();
    let start = Instant::now();
    g.load_edges(&st).unwrap();
    let reload = start.elapsed();
    let csr = g.out.heap_bytes() + g.inc.heap_bytes();
    assert_eq!(g.out.len() as u64, projected);
    assert_eq!(g.dropped_edges(), 0);

    // One file at a time: drop its first edge and add one to a file far
    // away, as a save that changes one import would.
    let mut read = Vec::new();
    let mut apply = Vec::new();
    for k in 0..50u64 {
        let f = t.files[(mix(k ^ 0xa11) % files as u64) as usize];
        let start = Instant::now();
        let mut list = st.file_edges_from(NodeId(f)).unwrap();
        read.push(start.elapsed());
        if !list.is_empty() {
            list.remove(0);
        }
        let far = t.files[(mix(k ^ 0xfa7) % files as u64) as usize];
        if far != f && !list.iter().any(|x| x.dst.0 == far) {
            list.push(FileEdge {
                dst: NodeId(far),
                kind: EdgeKind::Calls,
                confidence: Confidence::Resolved,
                count: 1,
            });
        }
        let delta = EdgeDelta {
            files: vec![(NodeId(f), list)],
        };
        let start = Instant::now();
        g.apply_edges(&delta).unwrap();
        apply.push(start.elapsed());
    }
    let max = |v: &[Duration]| v.iter().max().copied().unwrap();
    println!(
        "{files} files: {stored} stored edges -> {projected} file edges ({:.2} per file); \
         store built in {built:?}",
        projected as f64 / files as f64
    );
    println!(
        "  load (structure + edges + metrics) {load:?}; edges alone {reload:?} \
         (projection query and merge {projection:?})"
    );
    println!(
        "  CSR heap (out + inc) {:.1} MB; graph heap {:.1} MB",
        csr as f64 / 1e6,
        g.heap_bytes() as f64 / 1e6
    );
    println!(
        "  one file, 50 samples: file_edges_from median {:?} max {:?}; \
         apply_edges median {:?} max {:?}",
        median(&mut read.clone()),
        max(&read),
        median(&mut apply.clone()),
        max(&apply)
    );
}

#[test]
#[ignore = "measurement"]
fn edges_100k_files() {
    measure_edges(100_000);
}

#[test]
#[ignore = "measurement"]
fn edges_1m_files() {
    measure_edges(1_000_000);
}
