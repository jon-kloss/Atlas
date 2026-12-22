#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

use atlas_core::{Lang, MetricKey, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
#[cfg(unix)]
use atlas_graph::location::repo_dir;
use atlas_graph::location::{INDEX_FILE, cache_root, repo_dir_for};
use atlas_graph::schema::SCHEMA_VERSION;
use atlas_graph::{NodeRow, Store};

fn p(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn row(id: u64, kind: NodeKind, path: &str, file: Option<u64>) -> NodeRow {
    NodeRow {
        id: NodeId(id),
        parent: None,
        kind,
        subkind: Subkind(3),
        name: format!("n{id}"),
        path: p(path),
        file: file.map(NodeId),
        start_line: 1,
        end_line: 9,
        lang: Lang::Rust,
        flags: NodeFlags::EXPORTED,
        content_hash: (kind == NodeKind::File).then_some([7u8; 32]),
    }
}

fn expected_schema() -> Vec<(&'static str, Vec<&'static str>)> {
    vec![
        ("alias", vec!["old_path", "node"]),
        ("author", vec!["id", "name", "email"]),
        ("blame", vec!["file", "author", "lines"]),
        ("call_revision", vec!["file", "content_hash"]),
        (
            "call_site",
            vec![
                "file",
                "src",
                "line",
                "byte_col",
                "dst",
                "confidence",
                "projected_src",
            ],
        ),
        ("edge", vec!["src", "dst", "kind", "confidence", "count"]),
        ("edge_site", vec!["src", "dst", "kind", "file", "line"]),
        (
            "error_fact",
            vec![
                "file",
                "site",
                "kind",
                "symbol",
                "function_start",
                "line",
                "evidence_start",
                "evidence_end",
                "handler",
            ],
        ),
        (
            "history",
            vec!["file", "commit_time", "author", "added", "removed"],
        ),
        ("marker", vec!["node", "kind", "line", "confidence"]),
        ("meta", vec!["key", "value"]),
        ("metric", vec!["node", "key", "value"]),
        (
            "node",
            vec![
                "id",
                "hash",
                "parent",
                "kind",
                "subkind",
                "name",
                "path",
                "file",
                "start_line",
                "end_line",
                "lang",
                "flags",
                "content_hash",
            ],
        ),
        (
            "note",
            vec!["id", "node", "start_line", "end_line", "body", "shared"],
        ),
        (
            "parse_cache",
            vec![
                "content_hash",
                "lang",
                "fingerprint",
                "payload",
                "last_used",
            ],
        ),
        ("plot", vec!["node", "col", "row", "bucket"]),
        ("ref_name", vec!["name", "file"]),
        ("summary", vec!["node", "depth", "content_hash", "body"]),
        ("text_index", vec!["ident", "comment", "string"]),
        ("visit", vec!["node", "first_seen"]),
    ]
}

#[test]
fn schema_matches_sdd_18_4() {
    let store = Store::in_memory().unwrap();
    let conn = store.raw_connection();
    let mut tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    // FTS5 keeps its shadow tables beside `text_index`.
    tables.retain(|t| !t.starts_with("sqlite_") && !t.starts_with("text_index_"));
    let want = expected_schema();
    assert_eq!(
        tables,
        want.iter().map(|(t, _)| t.to_string()).collect::<Vec<_>>()
    );
    for (t, cols) in want {
        let got: Vec<String> = conn
            .prepare(&format!(
                "SELECT name FROM pragma_table_info('{t}') ORDER BY cid"
            ))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(got, cols, "{t}");
    }
    assert_eq!(
        store.meta("schema_version").unwrap().as_deref(),
        Some(SCHEMA_VERSION.to_string().as_str())
    );
}

#[test]
#[cfg(unix)]
fn repo_dir_vector_and_distinct_roots() {
    let c = Path::new("/cache/atlas");
    let a = repo_dir(c, Path::new("/home/dev/project"));
    assert_eq!(a, Path::new("/cache/atlas/709c4121a11c805a"));
    let b = repo_dir(c, Path::new("/home/dev/project-wt"));
    assert_ne!(a, b);
    assert_eq!(a.file_name().unwrap().len(), 16);
}

#[test]
fn repo_dir_for_canonicalises() {
    let t = tempfile::tempdir().unwrap();
    let sub = t.path().join("a");
    std::fs::create_dir(&sub).unwrap();
    let c = t.path().join("cache");
    let x = repo_dir_for(&c, &sub).unwrap();
    let y = repo_dir_for(&c, &sub.join("..").join("a")).unwrap();
    assert_eq!(x, y);
}

#[test]
fn cache_root_per_os() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |k: &str| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    };
    if cfg!(target_os = "macos") {
        assert_eq!(
            cache_root(env(&[("HOME", "/Users/j")])).unwrap(),
            PathBuf::from("/Users/j/Library/Caches/atlas")
        );
    } else if cfg!(target_os = "windows") {
        assert_eq!(
            cache_root(env(&[("LOCALAPPDATA", "C:\\Users\\j\\AppData\\Local")])).unwrap(),
            PathBuf::from("C:\\Users\\j\\AppData\\Local").join("atlas")
        );
    } else {
        assert_eq!(
            cache_root(env(&[("XDG_CACHE_HOME", "/x/cache"), ("HOME", "/home/j")])).unwrap(),
            PathBuf::from("/x/cache/atlas")
        );
        assert_eq!(
            cache_root(env(&[("XDG_CACHE_HOME", "rel"), ("HOME", "/home/j")])).unwrap(),
            PathBuf::from("/home/j/.cache/atlas")
        );
        assert_eq!(
            cache_root(env(&[("HOME", "/home/j")])).unwrap(),
            PathBuf::from("/home/j/.cache/atlas")
        );
    }
    assert!(cache_root(env(&[])).is_err());
}

#[cfg(unix)]
#[test]
fn permissions_are_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("cache").join("0123456789abcdef");
    let file = dir.join(INDEX_FILE);
    drop(Store::create(&file).unwrap());
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&file), 0o600);
    assert!(Store::create(&file).is_err(), "create must not overwrite");
}

#[test]
fn nodes_round_trip_extreme_id_and_non_utf8_path() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join(INDEX_FILE);
    let mut store = Store::create(&f).unwrap();
    let odd = RepoPath::from_bytes(b"dir/caf\xe9.rs".to_vec()).unwrap();
    let mut n = row(0xFFFF_FFFF_FFFF_FFFE, NodeKind::File, "x", None);
    n.path = odd.clone();
    let sym = row(5, NodeKind::Symbol, "x", Some(0xFFFF_FFFF_FFFF_FFFE));
    store
        .write(|tx| tx.upsert_nodes(&[n.clone(), sym.clone()]))
        .unwrap();
    drop(store);
    let store = Store::open_read_only(&f).unwrap();
    assert_eq!(store.node(n.id).unwrap().unwrap(), n);
    assert_eq!(
        store.node_by_path(&odd, NodeKind::File).unwrap().unwrap(),
        n
    );
    assert_eq!(store.symbols_of(n.id).unwrap(), vec![sym]);
    assert_eq!(
        store.known_files().unwrap(),
        vec![(n.id, odd, Some([7u8; 32]))]
    );
}

#[test]
fn upsert_replaces_and_delete_cascades() {
    let mut s = Store::in_memory().unwrap();
    let file = row(1, NodeKind::File, "a.rs", None);
    let sym = row(2, NodeKind::Symbol, "a.rs", Some(1));
    let mut child = row(3, NodeKind::File, "b.rs", None);
    child.parent = Some(NodeId(9));
    let module = row(9, NodeKind::Module, "", None);
    s.write(|tx| {
        // The child comes before its parent: a parent may come later.
        tx.upsert_nodes(&[file.clone(), sym.clone(), child.clone(), module])?;
        tx.set_metrics(&[
            (NodeId(1), MetricKey::Loc, 10.0),
            (NodeId(2), MetricKey::Loc, 4.0),
            (NodeId(2), MetricKey::Loc, 5.0),
        ])?;
        tx.add_aliases(&[(p("old.rs"), NodeId(1))])?;
        tx.set_meta("last_indexed_commit", "abc")
    })
    .unwrap();
    assert_eq!(
        s.metrics(MetricKey::Loc).unwrap(),
        vec![(NodeId(1), 10.0), (NodeId(2), 5.0)]
    );
    assert_eq!(s.alias(&p("old.rs")).unwrap(), Some(NodeId(1)));
    assert_eq!(
        s.meta("last_indexed_commit").unwrap().as_deref(),
        Some("abc")
    );
    assert_eq!(s.children(NodeId(9)).unwrap(), vec![child]);
    // The symbol's path is its file's: not stored, read from the file.
    assert_eq!(s.node(NodeId(2)).unwrap().unwrap(), sym);
    let own: Option<String> = s
        .raw_connection()
        .query_row("SELECT path FROM node WHERE hash = 2", [], |r| r.get(0))
        .unwrap();
    assert_eq!(own, None);
    assert_eq!(
        s.node_by_path(&p("a.rs"), NodeKind::Symbol).unwrap(),
        Some(sym)
    );
    s.write(|tx| tx.delete_symbols_of(NodeId(1))).unwrap();
    assert!(s.node(NodeId(2)).unwrap().is_none());
    assert!(s.node(NodeId(1)).unwrap().is_some());
    assert_eq!(s.metrics(MetricKey::Loc).unwrap(), vec![(NodeId(1), 10.0)]);
    s.write(|tx| tx.delete_nodes(&[NodeId(1)])).unwrap();
    let c = s.counts().unwrap();
    assert_eq!((c.nodes, c.metrics, c.aliases), (2, 0, 1));
    // The alias row stays (its writer owns it) but names no stored node.
    assert_eq!(s.alias(&p("old.rs")).unwrap(), None);
}

fn number(s: &Store, id: u64) -> Option<i64> {
    s.raw_connection()
        .query_row("SELECT id FROM node WHERE hash = ?1", [id as i64], |r| {
            r.get(0)
        })
        .ok()
}

/// Story #385: a node keeps its number when written again, a deleted
/// number is never given to another node, and rows that name a node the
/// store does not hold are refused.
#[test]
fn node_numbers_are_kept_and_never_reused() {
    let mut s = Store::in_memory().unwrap();
    let a = row(10, NodeKind::File, "a.rs", None);
    let b = row(11, NodeKind::File, "b.rs", None);
    s.write(|tx| tx.upsert_nodes(&[a.clone(), b.clone()]))
        .unwrap();
    assert_eq!((number(&s, 10), number(&s, 11)), (Some(1), Some(2)));
    let mut a2 = a.clone();
    a2.name = "renamed".into();
    s.write(|tx| tx.upsert_nodes(&[a2.clone()])).unwrap();
    assert_eq!(number(&s, 10), Some(1));
    assert_eq!(s.node(NodeId(10)).unwrap().unwrap(), a2);
    // Deleting the highest number and adding a node gives a new number.
    s.write(|tx| tx.delete_nodes(&[NodeId(11)])).unwrap();
    s.write(|tx| tx.upsert_nodes(&[row(12, NodeKind::File, "c.rs", None)]))
        .unwrap();
    assert_eq!(number(&s, 12), Some(3));
    s.write(|tx| tx.upsert_nodes(&[b])).unwrap();
    assert_eq!(number(&s, 11), Some(4));
    // Rows naming a node that is not stored are refused, and nothing of
    // the transaction stays.
    let e = s.write(|tx| {
        tx.set_metrics(&[(NodeId(10), MetricKey::Loc, 1.0)])?;
        tx.set_metrics(&[(NodeId(99), MetricKey::Loc, 1.0)])
    });
    assert!(e.is_err());
    assert!(s.metrics(MetricKey::Loc).unwrap().is_empty());
    assert!(
        s.write(|tx| tx.add_aliases(&[(p("x.rs"), NodeId(99))]))
            .is_err()
    );
    // Symbols kept by `retain_symbols_of` keep their numbers; the rest go.
    let mut s1 = row(20, NodeKind::Symbol, "a.rs", Some(10));
    s1.parent = Some(NodeId(10));
    let s2 = row(21, NodeKind::Symbol, "a.rs", Some(10));
    s.write(|tx| {
        tx.upsert_nodes(&[s1.clone(), s2])?;
        tx.set_metrics(&[(NodeId(20), MetricKey::Loc, 3.0)])
    })
    .unwrap();
    let n20 = number(&s, 20);
    s.write(|tx| tx.retain_symbols_of(NodeId(10), &[NodeId(20)]))
        .unwrap();
    assert_eq!(number(&s, 20), n20);
    assert_eq!(number(&s, 21), None);
    assert_eq!(s.symbols_of(NodeId(10)).unwrap(), vec![s1]);
    // Metrics of every symbol of the file go, as with a delete.
    assert!(s.metrics(MetricKey::Loc).unwrap().is_empty());
}

#[test]
fn failed_write_rolls_back() {
    let mut s = Store::in_memory().unwrap();
    let r: atlas_core::Result<()> = s.write(|tx| {
        tx.upsert_nodes(&[row(1, NodeKind::File, "a", None)])?;
        tx.set_meta("", "x")
    });
    assert!(r.is_err());
    assert_eq!(s.counts().unwrap().nodes, 0);
}

#[test]
fn for_each_node_filters_kinds() {
    let mut s = Store::in_memory().unwrap();
    s.write(|tx| {
        tx.upsert_nodes(&[
            row(1, NodeKind::File, "a", None),
            row(2, NodeKind::Symbol, "a", Some(1)),
            row(3, NodeKind::Module, "m", None),
        ])
    })
    .unwrap();
    let mut got = vec![];
    s.for_each_node(&[NodeKind::File, NodeKind::Module], |n| got.push(n.id.0))
        .unwrap();
    assert_eq!(got, [1, 3]);
    let mut all = 0;
    s.for_each_node(&[], |_| all += 1).unwrap();
    assert_eq!(all, 3);
}

/// `cargo test --release -p atlas-graph -- --ignored --nocapture large_write`
#[test]
#[ignore]
fn large_write() {
    let t = tempfile::tempdir().unwrap();
    let f = t.path().join(INDEX_FILE);
    let mut s = Store::create(&f).unwrap();
    let start = std::time::Instant::now();
    s.write(|tx| {
        let mut batch = Vec::with_capacity(10_000);
        let mut metrics = Vec::new();
        for i in 0..100_000u64 {
            let fid = i * 11 + 1;
            batch.push(row(
                fid,
                NodeKind::File,
                &format!("src/d{}/f{i}.rs", i % 500),
                None,
            ));
            metrics.push((NodeId(fid), MetricKey::Loc, i as f64));
            for j in 1..=10u64 {
                batch.push(row(
                    fid + j,
                    NodeKind::Symbol,
                    &format!("src/d{}/f{i}.rs", i % 500),
                    Some(fid),
                ));
            }
            if batch.len() >= 10_000 {
                tx.upsert_nodes(&batch)?;
                batch.clear();
            }
        }
        tx.upsert_nodes(&batch)?;
        tx.set_metrics(&metrics)
    })
    .unwrap();
    let secs = start.elapsed().as_secs_f64();
    let c = s.counts().unwrap();
    drop(s);
    let size = std::fs::metadata(&f).unwrap().len();
    println!("rows: {c:?}; {secs:.2} s; file {} MiB", size >> 20);
    assert_eq!((c.files, c.symbols), (100_000, 1_000_000));
}
