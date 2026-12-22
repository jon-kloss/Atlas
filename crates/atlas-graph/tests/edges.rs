//! Edge, site and name-index writes and reads (story #296).

use atlas_core::refs::name_key;
use atlas_core::{Confidence, EdgeKind, NodeId};
use atlas_core::{Lang, NodeFlags, NodeKind, RepoPath, Subkind};
use atlas_graph::{EdgeRow, NodeRow, SiteRow, Store};

const A: NodeId = NodeId(0xA000);
const B: NodeId = NodeId(0xB000);
// Above i64::MAX: negative in SQL.
const C: NodeId = NodeId(0xC000_0000_0000_0000);

/// Every node the tests name: rows of other tables need their nodes stored
/// (story #385).
const IDS: [u64; 7] = [
    0xA000,
    0xB000,
    0xC000_0000_0000_0000,
    0xA001,
    0xA002,
    0xB001,
    0xB002,
];

fn add_nodes(s: &mut Store, ids: impl IntoIterator<Item = u64>) {
    let rows: Vec<NodeRow> = ids
        .into_iter()
        .map(|id| NodeRow {
            id: NodeId(id),
            parent: None,
            kind: NodeKind::File,
            subkind: Subkind(0),
            name: String::new(),
            path: RepoPath::try_from(format!("n{id:x}").as_str()).unwrap(),
            file: None,
            start_line: 0,
            end_line: 0,
            lang: Lang::Rust,
            flags: NodeFlags::EMPTY,
            content_hash: None,
        })
        .collect();
    s.write(|tx| tx.upsert_nodes(&rows)).unwrap();
}

/// An in-memory store holding the nodes of [`IDS`].
fn store() -> Store {
    let mut s = Store::in_memory().unwrap();
    add_nodes(&mut s, IDS);
    s
}

fn edge(src: u64, dst: u64, kind: EdgeKind) -> EdgeRow {
    EdgeRow {
        src: NodeId(src),
        dst: NodeId(dst),
        kind,
        confidence: Confidence::Likely,
        count: 1,
    }
}

fn site(e: &EdgeRow, file: NodeId, line: u32) -> SiteRow {
    SiteRow {
        src: e.src,
        dst: e.dst,
        kind: e.kind,
        file,
        line,
    }
}

#[test]
fn calls_filter_each_candidate_and_require_a_current_revision() {
    use atlas_core::edge::CallRow;
    use atlas_graph::calls::FileCalls;

    let mut s = store();
    let mut file = s.node(A).unwrap().unwrap();
    file.content_hash = Some([1; 32]);
    let mut b = edge(A.0, B.0, EdgeKind::Calls);
    b.confidence = Confidence::Resolved;
    let mut c = edge(A.0, C.0, EdgeKind::Calls);
    c.confidence = Confidence::Possible;
    let row = |dst, column, confidence| CallRow {
        projected_src: None,
        src: A,
        line: 1,
        column,
        dst,
        confidence,
    };
    let calls = FileCalls::new(
        vec![
            row(B, Some(0), Confidence::Possible),
            row(C, Some(0), Confidence::Possible),
            row(B, Some(9), Confidence::Resolved),
        ],
        file.content_hash,
    );
    s.write(|tx| {
        tx.upsert_nodes(std::slice::from_ref(&file))?;
        tx.replace_file_links(A, &[b, c], &[site(&b, A, 1), site(&c, A, 1)], &calls)
    })
    .unwrap();
    let all = s.calls_from(A, Confidence::Possible, usize::MAX).unwrap();
    assert_eq!(all.ordered.len(), 2);
    assert_eq!(all.ordered[0].position_for(&[1; 32]), Some((1, 0)));
    assert_eq!(all.ordered[0].candidates[0].dst, C);
    let certain = s.calls_to(B, Confidence::Likely, 2).unwrap();
    assert_eq!(certain.ordered, all.ordered[1..]);
    let cut = s.calls_from(A, Confidence::Possible, 1).unwrap();
    assert!(cut.truncated && cut.ordered.is_empty());
    assert!(s.calls_to(B, Confidence::Possible, 0).unwrap().truncated);

    // Parse landed before a background relink.
    file.content_hash = Some([2; 32]);
    s.write(|tx| tx.upsert_nodes(&[file])).unwrap();
    assert!(
        s.calls_from(A, Confidence::Possible, 10)
            .unwrap()
            .ordered
            .is_empty()
    );
    assert!(
        s.calls_to(B, Confidence::Possible, 10)
            .unwrap()
            .ordered
            .is_empty()
    );
    assert_eq!(s.file_calls(A).unwrap(), calls);
    s.write(|tx| tx.delete_edges(&[(A, B, EdgeKind::Calls)]))
        .unwrap();
    assert_eq!(s.file_calls(A).unwrap().rows.len(), 1);
    s.write(|tx| tx.replace_file_edges(A, &[], &[])).unwrap();
    assert!(s.file_calls(A).unwrap().rows.is_empty());
}

#[test]
fn limited_reads_use_stable_ids_before_truncating() {
    use atlas_core::edge::CallRow;
    use atlas_graph::calls::FileCalls;

    for ids in [[A, B, C], [C, B, A]] {
        let mut s = Store::in_memory().unwrap();
        add_nodes(&mut s, ids.map(|id| id.0));
        for src in [A, B] {
            let targets = if src == A { vec![B, C] } else { vec![C] };
            let edges: Vec<_> = targets
                .iter()
                .map(|d| edge(src.0, d.0, EdgeKind::Calls))
                .collect();
            let sites: Vec<_> = edges.iter().map(|e| site(e, src, 1)).collect();
            let rows = edges
                .iter()
                .map(|e| CallRow {
                    src,
                    line: 1,
                    column: None,
                    dst: e.dst,
                    confidence: e.confidence,
                    projected_src: None,
                })
                .collect();
            s.write(|tx| tx.replace_file_links(src, &edges, &sites, &FileCalls::new(rows, None)))
                .unwrap();
        }
        let incoming = s.calls_to(C, Confidence::Possible, 1).unwrap();
        assert!(incoming.truncated);
        assert_eq!(incoming.unordered[0].src, A);
        let outgoing = s.calls_from(A, Confidence::Possible, 1).unwrap();
        assert!(outgoing.truncated);
        assert_eq!(outgoing.unordered[0].candidates[0].dst, C);
    }
}

#[test]
fn unlocated_calls_stay_file_only_and_unordered() {
    use atlas_core::edge::CallRow;
    use atlas_graph::calls::FileCalls;

    let mut s = store();
    let e = edge(A.0, B.0, EdgeKind::Calls);
    let calls = FileCalls::new(
        vec![CallRow {
            projected_src: None,
            src: A,
            line: 0,
            column: None,
            dst: B,
            confidence: e.confidence,
        }],
        None,
    );
    s.write(|tx| tx.replace_file_links(A, &[e], &[site(&e, A, 0)], &calls))
        .unwrap();
    let evidence = s.calls_to(B, Confidence::Likely, 10).unwrap();
    assert!(evidence.ordered.is_empty());
    let observation = &evidence.unordered[0];
    assert_eq!((observation.src, observation.file), (A, A));
    assert_eq!((observation.line, observation.column), (None, None));
    s.write(|tx| tx.delete_edges_of_kind(EdgeKind::Calls))
        .unwrap();
    assert!(s.file_calls(A).unwrap().rows.is_empty());
}

type Tables = (Vec<EdgeRow>, Vec<SiteRow>);

fn tables(s: &Store) -> Tables {
    let mut e = Vec::new();
    s.for_each_edge(|r| e.push(r)).unwrap();
    let mut t = Vec::new();
    s.for_each_site(|r| t.push(r)).unwrap();
    (e, t)
}

/// File A: two edges, three sites. File B: one edge, one site.
fn fill(s: &mut Store) -> (Vec<EdgeRow>, Vec<SiteRow>) {
    let a1 = edge(0xA001, 0xB001, EdgeKind::Calls);
    let a2 = edge(0xA001, 0xB002, EdgeKind::UsesType);
    let b1 = edge(0xB001, 0xA001, EdgeKind::Calls);
    let a_sites = vec![site(&a1, A, 3), site(&a1, A, 9), site(&a2, A, 4)];
    s.write(|tx| {
        tx.replace_file_edges(A, &[a1, a2], &a_sites)?;
        tx.replace_file_edges(B, &[b1], &[site(&b1, B, 7)])
    })
    .unwrap();
    (vec![a1, a2], a_sites)
}

#[test]
fn replacing_one_file_leaves_the_other_untouched() {
    let mut s = store();
    fill(&mut s);
    let before = tables(&s);
    let b_edges: Vec<_> = before
        .0
        .iter()
        .filter(|e| e.src == NodeId(0xB001))
        .copied()
        .collect();
    let b_sites: Vec<_> = before.1.iter().filter(|r| r.file == B).copied().collect();
    assert_eq!(b_edges.len(), 1);
    assert_eq!(b_sites.len(), 1);

    // A now has one different edge.
    let a3 = edge(0xA002, 0xB001, EdgeKind::Inherits);
    s.write(|tx| tx.replace_file_edges(A, &[a3], &[site(&a3, A, 1)]))
        .unwrap();
    let (e, t) = tables(&s);
    assert_eq!(e.len(), 2);
    assert!(e.contains(&a3));
    assert!(e.contains(&b_edges[0]));
    assert_eq!(
        t.iter()
            .filter(|r| r.file == B)
            .copied()
            .collect::<Vec<_>>(),
        b_sites
    );
    assert_eq!(t.iter().filter(|r| r.file == A).count(), 1);

    // Emptying A removes only A's rows.
    s.write(|tx| tx.replace_file_edges(A, &[], &[])).unwrap();
    let (e, t) = tables(&s);
    assert_eq!(e, b_edges);
    assert_eq!(t, b_sites);
}

#[test]
fn replacing_twice_is_idempotent_and_order_free() {
    let mut s = store();
    let (a_edges, a_sites) = fill(&mut s);
    let once = tables(&s);
    s.write(|tx| tx.replace_file_edges(A, &a_edges, &a_sites))
        .unwrap();
    assert_eq!(tables(&s), once);

    // The same rows given in another order, with a repeated site.
    let mut other = store();
    let b1 = edge(0xB001, 0xA001, EdgeKind::Calls);
    let mut e = a_edges.clone();
    e.reverse();
    let mut t = a_sites.clone();
    t.reverse();
    t.push(a_sites[0]);
    other
        .write(|tx| {
            tx.replace_file_edges(B, &[b1], &[site(&b1, B, 7)])?;
            tx.replace_file_edges(A, &e, &t)
        })
        .unwrap();
    assert_eq!(tables(&other), once);
}

#[test]
fn ownership_is_checked() {
    let mut s = store();
    let a1 = edge(0xA001, 0xB001, EdgeKind::Calls);
    // A site in another file.
    let err = s.write(|tx| tx.replace_file_edges(A, &[a1], &[site(&a1, B, 1)]));
    assert!(err.is_err());
    // An edge with no site.
    let err = s.write(|tx| tx.replace_file_edges(A, &[a1], &[]));
    assert!(err.is_err());
    // A site with no edge.
    let err = s.write(|tx| tx.replace_file_edges(A, &[], &[site(&a1, A, 1)]));
    assert!(err.is_err());
    // The same edge twice, even with different counts.
    let mut twice = a1;
    twice.count = 2;
    let err = s.write(|tx| tx.replace_file_edges(A, &[a1, twice], &[site(&a1, A, 1)]));
    assert!(err.is_err());
    assert_eq!(tables(&s), (vec![], vec![]));
}

#[test]
fn lookups_by_end_point_and_sites() {
    let mut s = store();
    let (a_edges, a_sites) = fill(&mut s);
    let out = s.edges_from(NodeId(0xA001)).unwrap();
    assert_eq!(out, a_edges);
    let into = s.edges_to(NodeId(0xA001)).unwrap();
    assert_eq!(into, vec![edge(0xB001, 0xA001, EdgeKind::Calls)]);
    assert!(s.edges_to(NodeId(0xA001 + 99)).unwrap().is_empty());
    let a1 = a_edges[0];
    assert_eq!(
        s.sites_of(a1.src, a1.dst, a1.kind).unwrap(),
        vec![a_sites[0], a_sites[1]]
    );
    assert!(
        s.sites_of(a1.src, a1.dst, EdgeKind::Reads)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn siteless_edges_are_replaced_by_kind() {
    let mut s = store();
    fill(&mut s);
    let cw = edge(0xA000, 0xB000, EdgeKind::ChangesWith);
    s.write(|tx| tx.upsert_edges(&[cw])).unwrap();
    assert_eq!(tables(&s).0.len(), 4);
    s.write(|tx| tx.delete_edges_of_kind(EdgeKind::ChangesWith))
        .unwrap();
    let (e, t) = tables(&s);
    assert_eq!(e.len(), 3);
    assert_eq!(t.len(), 4);
    assert!(e.iter().all(|e| e.kind != EdgeKind::ChangesWith));
}

/// Story #458: edges deleted by key, with the sites of the file that owns
/// the source; other edges and sites stay; unknown keys are skipped.
#[test]
fn edges_are_deleted_by_key() {
    let mut s = store();
    // Symbols 0xA001 and 0xA002 belong to file A, 0xB001 and 0xB002 to B.
    let mut rows = Vec::new();
    for (id, file) in [(0xA001, A), (0xA002, A), (0xB001, B), (0xB002, B)] {
        let mut r = s.node(NodeId(id)).unwrap().unwrap();
        r.file = Some(file);
        rows.push(r);
    }
    s.write(|tx| tx.upsert_nodes(&rows)).unwrap();
    let (a_edges, a_sites) = fill(&mut s);
    let tests = edge(0xA000, 0xB000, EdgeKind::Tests);
    let cw = edge(0xA000, 0xB000, EdgeKind::ChangesWith);
    s.write(|tx| tx.upsert_edges(&[tests, cw])).unwrap();
    let (e0, t0) = tables(&s);
    assert_eq!((e0.len(), t0.len()), (5, 4));

    let a1 = a_edges[0];
    s.write(|tx| {
        tx.delete_edges(&[
            (a1.src, a1.dst, a1.kind),
            (tests.src, tests.dst, tests.kind),
            // Not stored: the same ends with another kind, and an unknown
            // node.
            (a1.src, a1.dst, EdgeKind::Reads),
            (NodeId(0xF00D), a1.dst, a1.kind),
        ])
    })
    .unwrap();
    let (e, t) = tables(&s);
    let want_e: Vec<EdgeRow> = e0
        .iter()
        .filter(|x| **x != a1 && **x != tests)
        .copied()
        .collect();
    assert_eq!(e, want_e);
    assert!(e.contains(&cw), "another kind on the same ends stays");
    let want_t: Vec<SiteRow> = t0
        .iter()
        .filter(|x| (x.src, x.dst, x.kind) != (a1.src, a1.dst, a1.kind))
        .copied()
        .collect();
    assert_eq!(t, want_t);
    assert_eq!(t.len(), 2, "a2's site and b1's site");
    assert!(t.contains(&a_sites[2]));

    // Nothing left to delete: a no-op.
    s.write(|tx| tx.delete_edges(&[(a1.src, a1.dst, a1.kind)]))
        .unwrap();
    assert_eq!(tables(&s), (e, t));
    s.write(|tx| tx.delete_edges(&[])).unwrap();
}

#[test]
fn name_index_replace_and_lookup() {
    let mut s = store();
    let get = name_key("get");
    let set = name_key("set");
    s.write(|tx| {
        tx.replace_ref_names(A, &[get, set, get])?;
        tx.replace_ref_names(C, &[get])?;
        tx.replace_ref_names(B, &[get])
    })
    .unwrap();
    // Store id order is the signed order: C (negative) first.
    assert_eq!(s.files_referring(get).unwrap(), vec![C, A, B]);
    assert_eq!(s.files_referring(set).unwrap(), vec![A]);
    assert!(s.files_referring(name_key("nothing")).unwrap().is_empty());

    s.write(|tx| tx.replace_ref_names(A, &[set])).unwrap();
    assert_eq!(s.files_referring(get).unwrap(), vec![C, B]);
    s.write(|tx| tx.replace_ref_names(A, &[])).unwrap();
    assert!(s.files_referring(set).unwrap().is_empty());
    assert_eq!(s.files_referring(get).unwrap(), vec![C, B]);
}

fn ref_rows(s: &Store) -> Vec<(i64, i64)> {
    s.raw_connection()
        .prepare("SELECT name, file FROM ref_name ORDER BY name, file")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn name_index_write_paths_agree() {
    let [x, y, z] = [name_key("x"), name_key("y"), name_key("z")];
    // By file (needs ref_name_file).
    let mut by_file = store();
    by_file
        .write(|tx| {
            tx.replace_ref_names(A, &[x, y])?;
            tx.replace_ref_names(B, &[x])?;
            tx.replace_ref_names(A, &[y, z])
        })
        .unwrap();
    // Cold insert, then by primary key from the previous names.
    let mut by_key = store();
    by_key
        .write(|tx| {
            tx.insert_ref_names(A, &[x, y, x])?;
            tx.insert_ref_names(B, &[x])?;
            tx.replace_ref_names_from(A, &[x, y], &[y, z])
        })
        .unwrap();
    assert_eq!(ref_rows(&by_key), ref_rows(&by_file));
    assert_eq!(by_key.files_referring(x).unwrap(), vec![B]);
    by_key
        .write(|tx| tx.replace_ref_names_from(A, &[y, z], &[]))
        .unwrap();
    assert_eq!(by_key.files_referring(z).unwrap(), vec![]);
    assert_eq!(by_key.files_referring(x).unwrap(), vec![B]);
}

/// `ref_name` with and without `ref_name_file` at 1,000,000 rows: bytes per
/// row and the time of each write path. Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn measure_ref_name_index() {
    const FILES: u64 = 10_000;
    let names_of = |f: u64, round: u64| -> Vec<u64> {
        (0..100)
            .map(|j| {
                name_key(&format!(
                    "n{}",
                    (f * 7919 + j * 104_729 + round * 13) % 200_000
                ))
            })
            .collect()
    };
    for with_index in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("index.sqlite");
        let mut s = Store::create(&path).unwrap();
        add_nodes(&mut s, (0..FILES).map(|f| f * 0x9e37_79b9));
        if !with_index {
            s.raw_connection()
                .execute_batch("DROP INDEX ref_name_file")
                .unwrap();
        }
        let t0 = std::time::Instant::now();
        s.write(|tx| {
            for f in 0..FILES {
                tx.insert_ref_names(NodeId(f * 0x9e37_79b9), &names_of(f, 0))?;
            }
            Ok(())
        })
        .unwrap();
        let cold = t0.elapsed().as_secs_f64();
        s.raw_connection()
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        let rows: i64 = s
            .raw_connection()
            .query_row("SELECT count(*) FROM ref_name", [], |r| r.get(0))
            .unwrap();
        let bytes: u64 = s
            .table_bytes()
            .unwrap()
            .into_iter()
            .filter(|(n, _)| n.starts_with("ref_name"))
            .map(|(_, b)| b)
            .sum();
        // Replace 1,000 files' names by primary key.
        let t0 = std::time::Instant::now();
        s.write(|tx| {
            for f in 0..1_000 {
                tx.replace_ref_names_from(
                    NodeId(f * 0x9e37_79b9),
                    &names_of(f, 0),
                    &names_of(f, 1),
                )?;
            }
            Ok(())
        })
        .unwrap();
        let by_key = t0.elapsed().as_secs_f64() * 1e3 / 1_000.0;
        // Replace by file: 1,000 files with the index, 20 without (a scan each).
        let n = if with_index { 1_000 } else { 20 };
        let t0 = std::time::Instant::now();
        s.write(|tx| {
            for f in 1_000..1_000 + n {
                tx.replace_ref_names(NodeId(f * 0x9e37_79b9), &names_of(f, 1))?;
            }
            Ok(())
        })
        .unwrap();
        let by_file = t0.elapsed().as_secs_f64() * 1e3 / n as f64;
        println!(
            "ref_name_file index {}: {rows} rows, {bytes} bytes, {:.1} bytes/row; \
             cold insert {cold:.2} s; replace by key {by_key:.3} ms/file; replace by file {by_file:.3} ms/file",
            if with_index { "on" } else { "off" },
            bytes as f64 / rows as f64
        );
    }
}

#[test]
fn sqlite_supports_contentless_delete() {
    // `contentless_delete=1` needs SQLite 3.43 or later.
    let v = rusqlite_version(&Store::in_memory().unwrap());
    assert!(v >= (3, 43, 0), "SQLite {v:?}");
}

fn rusqlite_version(s: &Store) -> (u32, u32, u32) {
    let v: String = s
        .raw_connection()
        .query_row("SELECT sqlite_version()", [], |r| r.get(0))
        .unwrap();
    let mut it = v.split('.').map(|p| p.parse::<u32>().unwrap());
    (it.next().unwrap(), it.next().unwrap(), it.next().unwrap())
}

#[test]
fn text_index_insert_delete_and_match() {
    let s = Store::in_memory().unwrap();
    let c = s.raw_connection();
    let ins = "INSERT INTO text_index (rowid, ident, comment, string) VALUES (?1, ?2, ?3, ?4)";
    c.execute(ins, (C.as_i64(), "parse_cache load", "reads the cache", ""))
        .unwrap();
    c.execute(
        ins,
        (A.as_i64(), "render frame", "draws one frame", "hello"),
    )
    .unwrap();
    let hits = |q: &str| -> Vec<i64> {
        c.prepare("SELECT rowid FROM text_index WHERE text_index MATCH ?1 ORDER BY rowid")
            .unwrap()
            .query_map([q], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(hits("cache"), vec![C.as_i64()]);
    assert_eq!(hits("comment:frame"), vec![A.as_i64()]);
    assert!(hits("string:cache").is_empty());
    c.execute("DELETE FROM text_index WHERE rowid = ?1", [C.as_i64()])
        .unwrap();
    assert!(hits("cache").is_empty());
    assert_eq!(hits("frame"), vec![A.as_i64()]);
}

#[test]
fn table_bytes_covers_every_table_and_sums_to_the_file() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("index.sqlite");
    let mut s = Store::create(&path).unwrap();
    add_nodes(&mut s, IDS);
    fill(&mut s);
    s.write(|tx| tx.replace_ref_names(A, &[name_key("get")]))
        .unwrap();
    let c = s.raw_connection();
    c.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    let bytes = s.table_bytes().unwrap();
    let objects: Vec<String> = c
        .prepare(
            "SELECT name FROM sqlite_schema WHERE type IN ('table','index') \
             AND rootpage > 0 ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let names: Vec<&str> = bytes.iter().map(|(n, _)| n.as_str()).collect();
    for o in &objects {
        assert!(names.contains(&o.as_str()), "{o} missing from {names:?}");
    }
    for n in [
        "edge_dst",
        "edge_site",
        "ref_name",
        "ref_name_file",
        "text_index_data",
    ] {
        assert!(names.contains(&n), "{n}");
    }
    let page = c
        .query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0))
        .unwrap() as u64;
    let sum: u64 = bytes.iter().map(|(_, b)| b).sum();
    let file = std::fs::metadata(&path).unwrap().len();
    assert!(sum.abs_diff(file) <= page, "sum {sum}, file {file}");
}

/// Bytes of an empty store and per row of `edge_site` and `ref_name` at
/// 1,000,000 synthetic rows. Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn measure_bytes_per_row() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("index.sqlite");
    let mut s = Store::create(&path).unwrap();
    let checkpoint = |s: &Store| {
        s.raw_connection()
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    };
    checkpoint(&s);
    let empty = std::fs::metadata(&path).unwrap().len();
    println!("empty store: {empty} bytes");
    let size_of = |s: &Store, names: &[&str]| -> u64 {
        s.table_bytes()
            .unwrap()
            .into_iter()
            .filter(|(n, _)| names.contains(&n.as_str()))
            .map(|(_, b)| b)
            .sum()
    };
    let mut x = 0x9e37_79b9_7f4a_7c15u64;
    let mut rng = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let syms: Vec<u64> = (0..500_000).map(|_| rng()).collect();
    let files: Vec<u64> = (0..10_000).map(|_| rng()).collect();
    add_nodes(&mut s, syms.iter().chain(&files).copied());
    let started = std::time::Instant::now();
    s.write(|tx| {
        // 10,000 files, 100 sites each; sources are the file's 50 symbols.
        for (f, &file) in files.iter().enumerate() {
            let file = NodeId(file);
            let mut edges = Vec::new();
            let mut sites = Vec::new();
            for j in 0..100u64 {
                let e = EdgeRow {
                    src: NodeId(syms[f * 50 + (j as usize % 50)]),
                    dst: NodeId(syms[(rng() % 500_000) as usize]),
                    kind: EdgeKind::ALL[(rng() % 3 + 1) as usize],
                    confidence: Confidence::Likely,
                    count: 1,
                };
                edges.push(e);
                sites.push(SiteRow {
                    src: e.src,
                    dst: e.dst,
                    kind: e.kind,
                    file,
                    line: (j * 7 + rng() % 7) as u32 + 1,
                });
            }
            tx.replace_file_edges(file, &edges, &sites)?;
            // 100 names per file from 200,000 names.
            let names: Vec<u64> = (0..100).map(|_| syms[(rng() % 200_000) as usize]).collect();
            tx.replace_ref_names(file, &names)?;
        }
        Ok(())
    })
    .unwrap();
    println!("write: {:.2} s", started.elapsed().as_secs_f64());
    checkpoint(&s);
    let count = |t: &str| -> u64 {
        s.raw_connection()
            .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap() as u64
    };
    let sites = count("edge_site");
    let names = count("ref_name");
    let edges = count("edge");
    let site_b = size_of(&s, &["edge_site"]);
    let name_b = size_of(&s, &["ref_name"]);
    let name_ix = size_of(&s, &["ref_name_file"]);
    let edge_b = size_of(&s, &["edge", "edge_dst"]);
    println!(
        "edge_site: {sites} rows, {site_b} bytes, {:.1} bytes/row",
        site_b as f64 / sites as f64
    );
    println!(
        "ref_name: {names} rows, {name_b} bytes ({:.1}/row) + ref_name_file {name_ix} bytes ({:.1}/row)",
        name_b as f64 / names as f64,
        name_ix as f64 / names as f64
    );
    println!(
        "edge + edge_dst: {edges} rows, {edge_b} bytes, {:.1} bytes/row",
        edge_b as f64 / edges as f64
    );
    let t0 = std::time::Instant::now();
    let probe = s.edges_from(NodeId(syms[0])).unwrap();
    let e = probe[0];
    for _ in 0..20 {
        s.sites_of(e.src, e.dst, e.kind).unwrap();
    }
    println!(
        "sites_of: {:.2} ms each",
        t0.elapsed().as_secs_f64() * 1000.0 / 20.0
    );
}
