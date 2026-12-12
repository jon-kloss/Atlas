//! The in-memory graph: round trip, CSR, determinism, symbol blocks, apply.

use atlas_core::{
    Confidence, EdgeKind, Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind,
    SymbolKind,
};
use atlas_graph::{EdgeRow, Graph, GraphChange, Ix, Load, NodeRow, Store};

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
    // An edge to a symbol is outside the structure CSR and counted.
    let sym = t
        .rows
        .iter()
        .find(|r| r.kind == NodeKind::Symbol)
        .unwrap()
        .id;
    st.write(|w| {
        w.upsert_edges(&[EdgeRow {
            src: NodeId(t.files[0]),
            dst: sym,
            kind: EdgeKind::Calls,
            confidence: Confidence::Exact,
            count: 1,
        }])
    })
    .unwrap();
    let g = Graph::load(&st, Load::Structure).unwrap();
    assert_eq!(g.dropped_edges(), 1);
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
    st.write(|w| w.upsert_nodes(&[node(5, Some(99), NodeKind::File, "a", "a")]))
        .unwrap();
    assert!(Graph::load(&st, Load::Structure).is_err());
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
                    "DELETE FROM metric WHERE node = ?1 AND key = ?2",
                    rusqlite_params(n.as_i64(), k.value()),
                )
                .unwrap();
        }
    }
    for n in &c.removed {
        st.raw_connection()
            .execute("DELETE FROM edge WHERE src = ?1 OR dst = ?1", [n.as_i64()])
            .unwrap();
        st.raw_connection()
            .execute("DELETE FROM metric WHERE node = ?1", [n.as_i64()])
            .unwrap();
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
