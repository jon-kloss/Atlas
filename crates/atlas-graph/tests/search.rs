//! Name search: order, store loading, incremental change, query modes,
//! hostile input, and (ignored) timing at 1,000,000 files.

use atlas_core::{Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::search::{
    Field, NameHit, NameIndex, NameRow, Query, SearchOpts, Tier, TopHits, finish, search_names,
    search_range,
};
use atlas_graph::{NodeRow, Store};

fn p(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn file(id: u64, path: &str, rank: f32) -> NameRow {
    NameRow::file(NodeId(id), &p(path), rank)
}

fn sym(id: u64, file: u64, q: &str) -> NameRow {
    NameRow::symbol(NodeId(id), NodeId(file), q.as_bytes(), Lang::Rust, 0.0)
}

fn all() -> SearchOpts {
    SearchOpts::default()
}

fn ids(hits: &[NameHit]) -> Vec<u64> {
    hits.iter().map(|h| h.node.0).collect()
}

fn fixture_rows() -> Vec<NameRow> {
    vec![
        file(1, "src/main.rs", 5.0),
        file(2, "src/shape.rs", 9.0),
        file(3, "tests/map_test.rs", 1.0),
        file(4, "docs/manual.md", 0.0),
        sym(10, 1, "main"),
        sym(11, 2, "Shape"),
        sym(12, 2, "Shape::area"),
        sym(13, 2, "Shape::arc_len"),
        sym(14, 1, "get_config"),
        sym(15, 1, "gc_flag_reg"),
        sym(16, 3, "HttpResponse"),
        sym(17, 3, "parse_header"),
        sym(18, 2, "<Circle as Area>::area"),
    ]
}

#[test]
fn rank_orders_equal_matches_then_score_name_id() {
    // Same name in two files: the higher-ranked file's symbol comes first.
    let ix = NameIndex::build([
        file(1, "a.rs", 1.0),
        file(2, "b.rs", 7.0),
        sym(10, 1, "parse"),
        sym(11, 2, "parse"),
    ]);
    let hits = search_names(&ix, "parse", 10, all());
    assert_eq!(ids(&hits), vec![11, 10]);
    assert_eq!(hits[0].rank, 7.0);

    // Equal rank: score, then name, then id.
    let ix = NameIndex::build([
        file(1, "a.rs", 0.0),
        sym(12, 1, "parse_b"),
        sym(11, 1, "parse_a"),
        sym(13, 1, "parse_a"),
        sym(10, 1, "parse_long"),
    ]);
    let hits = search_names(&ix, "parse", 10, all());
    assert!(hits.iter().all(|h| h.tier == Tier::Prefix));
    assert_eq!(ids(&hits), vec![11, 13, 12, 10]);
    assert!(hits[0].score > hits[3].score);

    // Tier beats rank: an exact match in a low-ranked file wins.
    let ix = NameIndex::build([
        file(1, "a.rs", 0.0),
        file(2, "b.rs", 100.0),
        sym(10, 1, "load"),
        sym(11, 2, "loader"),
        sym(12, 2, "lxoxaxd"),
    ]);
    assert_eq!(ids(&search_names(&ix, "load", 10, all())), vec![10, 11, 12]);
}

#[test]
fn gcfg_prefers_get_config() {
    let ix = NameIndex::build(fixture_rows());
    let hits = search_names(&ix, "gcfg", 10, all());
    assert_eq!(ids(&hits)[..2], [14, 15]);
}

#[test]
fn set_file_ranks_reaches_symbols() {
    let mut ix = NameIndex::build(fixture_rows());
    ix.set_file_ranks(|id| if id == NodeId(3) { 50.0 } else { 1.0 });
    let hits = search_names(&ix, "pa", 10, all());
    assert_eq!(hits[0].node, NodeId(17), "parse_header is in the top file");
    ix.set_file_ranks(|_| f32::NAN);
    assert!(
        search_names(&ix, "", 50, all())
            .iter()
            .all(|h| h.rank == 0.0)
    );
}

fn node(id: u64, kind: NodeKind, path: &str, name: &str, file: Option<u64>) -> NodeRow {
    NodeRow {
        id: NodeId(id),
        parent: None,
        kind,
        subkind: Subkind(0),
        name: name.into(),
        path: p(path),
        file: file.map(NodeId),
        start_line: 1,
        end_line: 2,
        lang: Lang::Rust,
        flags: NodeFlags::default(),
        content_hash: None,
    }
}

#[test]
fn from_store_indexes_every_file_and_symbol_once() {
    let mut store = Store::in_memory().unwrap();
    let mut rows = vec![
        node(1, NodeKind::Unit, "", "root", None),
        node(2, NodeKind::Module, "src", "src", None),
    ];
    let mut want = Vec::new();
    for f in 0..20u64 {
        let fid = 100 + f;
        rows.push(node(fid, NodeKind::File, &format!("src/f{f}.rs"), "", None));
        want.push(fid);
        for s in 0..(f % 4) {
            let sid = 1000 + f * 10 + s;
            let path = format!("src/f{f}.rs");
            rows.push(node(
                sid,
                NodeKind::Symbol,
                &path,
                &format!("T{f}::m{s}"),
                Some(fid),
            ));
            want.push(sid);
        }
    }
    // A big id that is negative as i64, to cross the signed order.
    rows.push(node(u64::MAX - 3, NodeKind::File, "src/z.rs", "", None));
    want.push(u64::MAX - 3);
    store.write(|w| w.upsert_nodes(&rows)).unwrap();

    let ix = NameIndex::from_store(&store).unwrap();
    assert_eq!(ix.live(), want.len());
    let mut got: Vec<u64> = (0..ix.len()).map(|e| ix.id(e).0).collect();
    got.sort_unstable();
    want.sort_unstable();
    assert_eq!(got, want);
    let hit = &search_names(&ix, "T7::m2", 1, all())[0];
    assert_eq!(hit.node, NodeId(1072));
    assert_eq!(hit.field, Field::Qualified);
    assert_eq!(ix.path(hit.entry as usize), Some(&b"src/f7.rs"[..]));
    // Every row of the empty query, once.
    let every = search_names(&ix, "", 1000, all());
    let mut seen = ids(&every);
    seen.sort_unstable();
    assert_eq!(seen, want);
}

const QUERIES: &[&str] = &[
    "",
    "a",
    "ma",
    "main",
    "shape",
    "Shape::ar",
    "area",
    "src/ma",
    "gcfg",
    "hr",
    "par",
    "rs",
    "md",
    "zz",
    "s",
    "/",
    "::",
    ".",
    "x_y",
];

fn key(hits: &[NameHit]) -> Vec<(u64, Tier, i32, Vec<u32>, Field)> {
    hits.iter()
        .map(|h| (h.node.0, h.tier, h.score as i32, h.matched.clone(), h.field))
        .collect()
}

#[test]
fn apply_matches_a_rebuild() {
    let mut ix = NameIndex::build(fixture_rows());
    // Change shape.rs: it comes back with one renamed symbol and one gone.
    // Remove tests/map_test.rs (its symbols go with it). Add a new file.
    ix.apply(
        &[NodeId(2), NodeId(3)],
        [
            file(2, "src/shape.rs", 9.0),
            sym(11, 2, "Shape"),
            sym(12, 2, "Shape::perimeter"),
            sym(18, 2, "<Circle as Area>::area"),
            sym(30, 5, "new_helper"),
            file(5, "src/new.rs", 3.0),
        ],
    );
    // Replace one symbol in place (same id, new name).
    ix.apply(&[], [sym(14, 1, "get_settings")]);
    let rebuilt = NameIndex::build([
        file(1, "src/main.rs", 5.0),
        file(2, "src/shape.rs", 9.0),
        file(4, "docs/manual.md", 0.0),
        file(5, "src/new.rs", 3.0),
        sym(10, 1, "main"),
        sym(11, 2, "Shape"),
        sym(12, 2, "Shape::perimeter"),
        sym(14, 1, "get_settings"),
        sym(15, 1, "gc_flag_reg"),
        sym(18, 2, "<Circle as Area>::area"),
        sym(30, 5, "new_helper"),
    ]);
    assert_eq!(ix.live(), rebuilt.live());
    for q in QUERIES
        .iter()
        .chain(&["perim", "settings", "helper", "http", "arc"])
    {
        assert_eq!(
            key(&search_names(&ix, q, 50, all())),
            key(&search_names(&rebuilt, q, 50, all())),
            "query {q:?}"
        );
    }
    assert!(search_names(&ix, "HttpResponse", 5, all()).is_empty());
    let h = &search_names(&ix, "new_helper", 1, all())[0];
    assert_eq!(h.rank, 3.0, "a symbol added with its file takes its rank");
}

#[test]
fn a_symbol_added_before_its_file_is_linked_later() {
    let mut ix = NameIndex::build([]);
    ix.apply(&[], [sym(30, 5, "helper")]);
    ix.apply(&[], [file(9, "src/other.rs", 1.0)]);
    ix.apply(&[], [file(5, "src/new.rs", 3.0)]);
    let rebuilt = NameIndex::build([
        sym(30, 5, "helper"),
        file(9, "src/other.rs", 1.0),
        file(5, "src/new.rs", 3.0),
    ]);
    let h = &search_names(&ix, "helper", 1, all())[0];
    assert_eq!(h.rank, 3.0);
    assert_eq!(ix.path(h.entry as usize), Some(&b"src/new.rs"[..]));
    for q in ["helper", "", "rs", "new"] {
        assert_eq!(
            key(&search_names(&ix, q, 10, all())),
            key(&search_names(&rebuilt, q, 10, all()))
        );
    }
}

#[test]
fn reversed_and_out_of_range_ranges_are_empty() {
    let ix = NameIndex::build(fixture_rows());
    let q = Query::new("ma", all());
    let mut top = TopHits::new(5);
    #[allow(clippy::reversed_empty_ranges)]
    search_range(&ix, &q, 5..3, &mut top);
    search_range(&ix, &q, 1000..2000, &mut top);
    assert!(top.is_empty());
    let mut ix = NameIndex::build([file(1, "a.rs", -0.0), file(2, "b.rs", 0.0)]);
    ix.set_file_ranks(|id| if id == NodeId(1) { -0.0 } else { 0.0 });
    assert_eq!(
        ids(&search_names(&ix, "", 2, all())),
        vec![1, 2],
        "-0.0 ranks as 0.0"
    );
}

#[test]
fn path_and_qualified_queries() {
    let ix = NameIndex::build(fixture_rows());
    let hits = search_names(&ix, "src/ma", 10, all());
    assert_eq!(hits[0].node, NodeId(1));
    assert_eq!(hits[0].field, Field::Path);
    assert_eq!(hits[0].matched, vec![0, 1, 2, 3, 4, 5]);
    assert!(hits.iter().all(|h| h.kind == NodeKind::File));

    let hits = search_names(&ix, "Shape::ar", 10, all());
    assert_eq!(ids(&hits)[..2], [12, 13]);
    assert!(hits.iter().all(|h| h.field == Field::Qualified));

    // A dotted query still finds files by name.
    let hits = search_names(&ix, "main.rs", 10, all());
    assert_eq!(hits[0].node, NodeId(1));
    assert_eq!(hits[0].tier, Tier::Exact);
    assert_eq!(hits[0].field, Field::Name);

    // Short names by default: "area" finds both area methods, not the files.
    let hits = search_names(&ix, "area", 10, all());
    assert_eq!(ids(&hits[..2]), vec![12, 18]);
    assert!(hits[..2].iter().all(|h| h.tier == Tier::Exact));

    // Kind filters.
    let opts = SearchOpts {
        files: false,
        symbols: true,
    };
    assert!(
        search_names(&ix, "ma", 10, opts)
            .iter()
            .all(|h| h.kind == NodeKind::Symbol)
    );
}

#[test]
fn initials_and_misspellings() {
    let ix = NameIndex::build(fixture_rows());
    let hits = search_names(&ix, "hr", 5, all());
    assert_eq!(hits[0].node, NodeId(16));
    assert_eq!(hits[0].tier, Tier::WordStart);
    let hits = search_names(&ix, "prshdr", 5, all());
    assert_eq!(hits[0].node, NodeId(17));
    assert!(search_names(&ix, "prsx", 5, all()).is_empty());
}

#[test]
fn hostile_input_never_panics() {
    let long = "a".repeat(10_000);
    let ix = NameIndex::build([
        NameRow::file(
            NodeId(1),
            &RepoPath::from_bytes(b"d\xff/f\xfe\xfd.rs".to_vec()).unwrap(),
            0.0,
        ),
        NameRow::symbol(
            NodeId(2),
            NodeId(1),
            b"\xc3\x28::x\xa0\xa1",
            Lang::Rust,
            0.0,
        ),
        NameRow::symbol(
            NodeId(3),
            NodeId(1),
            "Größe::café_ñ".as_bytes(),
            Lang::Rust,
            0.0,
        ),
        NameRow::symbol(NodeId(4), NodeId(99), long.as_bytes(), Lang::Rust, 0.0),
        NameRow::symbol(NodeId(5), NodeId(1), b"", Lang::Rust, 0.0),
    ]);
    for q in [
        "",
        " ",
        long.as_str(),
        "\u{0}",
        "é",
        "ñ",
        "café",
        "Größe::c",
        "/",
        "::",
        ".",
        "x",
        "ff",
        "a/b/c/d",
        "🦀",
        &"a".repeat(256),
        &"a".repeat(257),
    ] {
        for limit in [0, 1, 3, 100] {
            let hits = search_names(&ix, q, limit, all());
            assert!(hits.len() <= limit);
            for h in &hits {
                assert!(h.matched.len() <= 64);
            }
        }
    }
    assert!(
        search_names(&ix, &long, 10, all()).is_empty(),
        "over MAX_QUERY"
    );
    let hits = search_names(&ix, "café", 5, all());
    assert_eq!(hits[0].node, NodeId(3));
    assert_eq!(hits[0].tier, Tier::Prefix, "short name café_ñ");
    assert_eq!(hits[0].matched, vec![0, 1, 2, 3, 4]);
    // 256 a's: the long symbol (no owner file, tail kept) matches by prefix.
    let hits = search_names(&ix, &"a".repeat(256), 5, all());
    assert_eq!(ids(&hits), vec![4]);
    assert_eq!(hits[0].matched.len(), 64);
}

#[test]
fn chunked_scan_equals_one_pass_and_repeats() {
    let rows: Vec<NameRow> = (0..2000u64)
        .flat_map(|f| {
            let fid = f * 100;
            let mut v = vec![file(
                fid,
                &format!("m{}/file_{}.rs", f % 17, f),
                (f % 7) as f32,
            )];
            for s in 0..5 {
                v.push(sym(
                    fid + 1 + s,
                    fid,
                    &format!("Type{}::do_thing_{}", f % 13, s),
                ));
            }
            v
        })
        .collect();
    let ix = NameIndex::build(rows);
    for q in [
        "", "d", "dt", "do_th", "file_1", "m3/fi", "Type1::d", "thing", "ty", "zq",
    ] {
        let one = search_names(&ix, q, 25, all());
        assert_eq!(key(&one), key(&search_names(&ix, q, 25, all())));
        let query = Query::new(q, all());
        let mut top = TopHits::new(25);
        let n = ix.len();
        for c in 0..7 {
            let mut part = TopHits::new(25);
            search_range(&ix, &query, c * n / 7..(c + 1) * n / 7, &mut part);
            top.merge(&ix, part);
        }
        assert_eq!(key(&finish(&ix, &query, top)), key(&one), "query {q:?}");
    }
}

// ---- timing --------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const SYLLABLES: &[&str] = &[
    "get", "set", "con", "fig", "par", "se", "read", "write", "buf", "fer", "load", "store",
    "node", "id", "map", "list", "item", "tree", "walk", "path", "file", "name", "to", "from",
    "str", "ing", "handle", "er", "req", "uest", "res", "ponse", "http", "user", "auth", "token",
    "cache", "key", "val", "ue", "init", "run", "task", "pool", "spawn", "lock", "time", "out",
    "err", "or", "check", "is", "has", "new", "build", "draw", "scene", "graph", "edge", "count",
    "max", "min", "len", "size", "x", "q", "z", "v2", "io", "db", "sql", "row", "col",
];

fn word(r: &mut Rng) -> String {
    let n = 1 + r.below(3);
    (0..n)
        .map(|_| SYLLABLES[r.below(SYLLABLES.len() as u64) as usize])
        .collect()
}

fn ident(r: &mut Rng) -> String {
    let words: Vec<String> = (0..1 + r.below(4)).map(|_| word(r)).collect();
    match r.below(10) {
        0..=5 => words.join("_"),
        6..=7 => {
            let mut s = words[0].clone();
            for w in &words[1..] {
                s.push_str(&cap(w));
            }
            s
        }
        _ => words.iter().map(|w| cap(w)).collect(),
    }
}

fn cap(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

fn synthetic(files: u64, per_file: u64, seed: u64) -> impl Iterator<Item = NameRow> {
    let mut r = Rng(seed);
    let dirs: Vec<String> = (0..5000).map(|_| word(&mut r)).collect();
    (0..files).flat_map(move |f| {
        let depth = 1 + r.below(5);
        let mut path: Vec<&str> = (0..depth)
            .map(|_| dirs[r.below(dirs.len() as u64) as usize].as_str())
            .collect();
        let fname = format!("{}.rs", ident(&mut r).to_ascii_lowercase());
        path.push(&fname);
        let fid = (f + 1) << 20;
        let mut v = vec![NameRow::file(
            NodeId(fid),
            &p(&path.join("/")),
            r.below(1000) as f32,
        )];
        // Between 0 and twice the mean, so the total is about files * per_file.
        let n = r.below(2 * per_file + 1);
        let owner = cap(&ident(&mut r));
        for s in 0..n {
            let name = ident(&mut r);
            let q = if r.below(10) < 4 {
                format!("{owner}::{name}")
            } else {
                name
            };
            v.push(NameRow::symbol(
                NodeId(fid + 1 + s),
                NodeId(fid),
                q.as_bytes(),
                Lang::Rust,
                0.0,
            ));
        }
        v.into_iter()
    })
}

/// A query as typed: the start of a name (`prefix`) or bytes picked at
/// random positions of it, in order (`scattered`), lower case.
fn pick_query(ix: &NameIndex, r: &mut Rng, len: usize, scattered: bool) -> String {
    loop {
        let e = r.below(ix.len() as u64) as usize;
        let name = ix.short_name(e);
        if name.len() < len {
            continue;
        }
        let pos: Vec<usize> = if scattered {
            let mut pos = Vec::new();
            while pos.len() < len {
                let k = r.below(name.len() as u64) as usize;
                if !pos.contains(&k) {
                    pos.push(k);
                }
            }
            pos.sort_unstable();
            pos
        } else {
            (0..len).collect()
        };
        return pos
            .iter()
            .map(|k| name[*k].to_ascii_lowercase() as char)
            .collect();
    }
}

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// `cargo test --release -p atlas-graph --test search -- --ignored --nocapture`
/// `ATLAS_SEARCH_FILES` and `ATLAS_SEARCH_SYMBOLS_PER_FILE` change the size.
#[test]
#[ignore]
fn timing_at_one_million_files() {
    use std::time::Instant;
    let files: u64 = std::env::var("ATLAS_SEARCH_FILES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    let per_file: u64 = std::env::var("ATLAS_SEARCH_SYMBOLS_PER_FILE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let t = Instant::now();
    let ix = NameIndex::build(synthetic(files, per_file, 7));
    let build = t.elapsed();
    let n = ix.len();
    let heap = ix.heap_bytes();
    println!(
        "entries {n} ({files} files), build {:.0} ms (rows generated inside), heap {:.1} MB, {:.1} bytes/entry",
        ms(build),
        heap as f64 / 1e6,
        heap as f64 / n as f64
    );
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let mut ix = ix;
    for (ranks, scattered) in [
        ("random file ranks, name prefixes", false),
        ("random file ranks, scattered letters", true),
        ("all ranks 0, name prefixes", false),
        ("all ranks 0, scattered letters", true),
    ] {
        if ranks.starts_with("all ranks 0") {
            ix.set_file_ranks(|_| 0.0);
        }
        println!("{ranks}:");
        let ix = &ix;
        let mut r = Rng(99);
        for len in [1usize, 2, 3, 5, 8] {
            let mut single = Vec::new();
            let mut multi = Vec::new();
            let mut found = 0usize;
            for _ in 0..21 {
                let q = pick_query(ix, &mut r, len, scattered);
                let t = Instant::now();
                let hits = search_names(ix, &q, 50, SearchOpts::default());
                single.push(ms(t.elapsed()));
                found += hits.len();
                let t = Instant::now();
                let query = Query::new(&q, SearchOpts::default());
                let parts: Vec<TopHits> = std::thread::scope(|s| {
                    let handles: Vec<_> = (0..threads)
                        .map(|c| {
                            let (ix, query) = (ix, &query);
                            s.spawn(move || {
                                let mut top = TopHits::new(50);
                                search_range(
                                    ix,
                                    query,
                                    c * n / threads..(c + 1) * n / threads,
                                    &mut top,
                                );
                                top
                            })
                        })
                        .collect();
                    handles.into_iter().map(|h| h.join().unwrap()).collect()
                });
                let mut top = TopHits::new(50);
                for part in parts {
                    top.merge(ix, part);
                }
                let multi_hits = finish(ix, &query, top);
                multi.push(ms(t.elapsed()));
                assert_eq!(multi_hits, hits, "chunked result differs for {q:?}");
            }
            for v in [&mut single, &mut multi] {
                v.sort_by(f64::total_cmp);
            }
            println!(
                "query length {len}: single thread median {:.1} ms, worst {:.1} ms; {threads} threads median {:.1} ms, worst {:.1} ms; {:.1} hits per query",
                single[single.len() / 2],
                single[single.len() - 1],
                multi[multi.len() / 2],
                multi[multi.len() - 1],
                found as f64 / single.len() as f64
            );
        }
    }
}
