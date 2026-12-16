//! History, author and blame reads and writes (story #314).

use atlas_core::{Confidence, EdgeKind, Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind};
use atlas_graph::{EdgeRow, HistoryRow, NodeRow, SiteRow, Store};

const A: NodeId = NodeId(0xA000);
const B: NodeId = NodeId(0xB000);
// Above i64::MAX: negative in SQL.
const C: NodeId = NodeId(0xC000_0000_0000_0000);

/// A store holding file nodes `ids`: history, blame and edge rows need
/// their nodes stored (story #385).
fn store_with(ids: impl IntoIterator<Item = u64>) -> Store {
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
    let mut s = Store::in_memory().unwrap();
    s.write(|tx| tx.upsert_nodes(&rows)).unwrap();
    s
}

fn store() -> Store {
    store_with([A.0, B.0, C.0])
}

fn row(file: NodeId, t: i64, author: u32, added: u32, removed: u32) -> HistoryRow {
    HistoryRow {
        file,
        commit_time: t,
        author,
        added,
        removed,
    }
}

#[test]
fn history_round_trip() {
    let mut s = store();
    let rows = [
        row(A, 300, 1, 5, 1),
        row(A, 100, 2, 10, 0),
        row(C, 200, 1, 1, 1),
    ];
    s.write(|w| w.append_history(&rows)).unwrap();
    assert_eq!(
        s.history_of(A).unwrap(),
        vec![row(A, 100, 2, 10, 0), row(A, 300, 1, 5, 1)]
    );
    assert_eq!(s.history_of(C).unwrap(), vec![row(C, 200, 1, 1, 1)]);
    assert!(s.history_of(B).unwrap().is_empty());
    let mut all = Vec::new();
    s.for_each_history(|r| all.push(r)).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(s.history_count().unwrap(), 3);
    s.write(|w| w.delete_history_of(&[A])).unwrap();
    assert_eq!(s.history_count().unwrap(), 1);
    s.write(|w| w.clear_history()).unwrap();
    assert_eq!(s.history_count().unwrap(), 0);
}

#[test]
fn authors_replace_by_id() {
    let mut s = store();
    s.write(|w| w.replace_authors(&[(1, "Ann", "ann@example.com"), (2, "Bo", "bo@example.com")]))
        .unwrap();
    s.write(|w| w.replace_authors(&[(2, "Bo B", "bo@example.com")]))
        .unwrap();
    let a = s.authors().unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!((a[1].id, a[1].name.as_str()), (2, "Bo B"));
    s.write(|w| w.clear_authors()).unwrap();
    assert!(s.authors().unwrap().is_empty());
}

#[test]
fn blame_replace() {
    let mut s = store();
    s.write(|w| {
        w.replace_blame(A, &[(1, 10), (2, 5)])?;
        w.replace_blame(C, &[(1, 3)])
    })
    .unwrap();
    assert_eq!(s.blame_of(A).unwrap(), vec![(1, 10), (2, 5)]);
    s.write(|w| w.replace_blame(A, &[(2, 7)])).unwrap();
    assert_eq!(s.blame_of(A).unwrap(), vec![(2, 7)]);
    assert_eq!(s.blamed_files().unwrap().len(), 2);
    s.write(|w| w.replace_blame(A, &[])).unwrap();
    assert_eq!(s.blamed_files().unwrap(), vec![C]);
}

#[test]
fn blame_owners_take_the_most_lines() {
    let mut s = store();
    s.write(|w| {
        w.replace_blame(A, &[(1, 10), (2, 15), (3, 15)])?;
        w.replace_blame(B, &[(4, 1)])?;
        w.replace_blame(C, &[(2, 3), (1, 3)])
    })
    .unwrap();
    let mut owners = s.blame_owners().unwrap();
    owners.sort();
    // A tie goes to the lower author id.
    assert_eq!(owners, vec![(A, 2, 15), (B, 4, 1), (C, 1, 3)]);
    s.write(|w| w.clear_blame()).unwrap();
    assert!(s.blame_owners().unwrap().is_empty());
}

#[test]
fn churn_window() {
    let mut s = store();
    s.write(|w| {
        w.append_history(&[
            row(A, 100, 1, 10, 0),
            row(A, 300, 1, 5, 1),
            row(B, 50, 1, 2, 2),
            row(C, 300, 1, 1, 1),
        ])
    })
    .unwrap();
    let mut all = s.churn_since(i64::MIN).unwrap();
    all.sort();
    assert_eq!(all, vec![(A, 2, 16), (B, 1, 4), (C, 1, 2)]);
    let mut recent = s.churn_since(100).unwrap();
    recent.sort();
    assert_eq!(recent, vec![(A, 2, 16), (C, 1, 2)]);
    assert_eq!(s.churn_since(301).unwrap(), vec![]);
}

fn changes_with(src: NodeId, dst: NodeId) -> EdgeRow {
    EdgeRow {
        src,
        dst,
        kind: EdgeKind::ChangesWith,
        confidence: Confidence::Exact,
        count: 7,
    }
}

#[test]
fn changes_with_and_file_edges_do_not_touch_each_other() {
    let mut s = store();
    let dep = EdgeRow {
        src: A,
        dst: B,
        kind: EdgeKind::Imports,
        confidence: Confidence::Exact,
        count: 1,
    };
    let site = SiteRow {
        src: A,
        dst: B,
        kind: EdgeKind::Imports,
        file: A,
        line: 1,
    };
    s.write(|w| {
        w.replace_file_edges(A, &[dep], &[site])?;
        w.upsert_edges(&[changes_with(A, B)])
    })
    .unwrap();
    // The resolver rewriting its file's edges leaves changes-with alone.
    s.write(|w| w.replace_file_edges(A, &[], &[])).unwrap();
    let e = s.edges_from(A).unwrap();
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].kind, EdgeKind::ChangesWith);
    // Deleting changes-with leaves resolver edges alone.
    s.write(|w| w.replace_file_edges(A, &[dep], &[site]))
        .unwrap();
    s.write(|w| w.delete_edges_of_kind(EdgeKind::ChangesWith))
        .unwrap();
    let e = s.edges_from(A).unwrap();
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].kind, EdgeKind::Imports);
    assert_eq!(s.sites_of(A, B, EdgeKind::Imports).unwrap().len(), 1);
}

/// `cargo test --release -p atlas-graph --test history -- --ignored --nocapture`
#[test]
#[ignore = "timing at 1,000,000 rows; run by hand"]
fn churn_since_at_one_million_rows() {
    let files = 100_000u64;
    let mut s = store_with(1..=files);
    let rows: Vec<HistoryRow> = (0..1_000_000u64)
        .map(|i| HistoryRow {
            file: NodeId((i * 2_654_435_761) % files + 1),
            commit_time: 1_600_000_000 + (i as i64 % 1_000) * 86_400 / 3,
            author: (i % 500) as u32 + 1,
            added: (i % 40) as u32,
            removed: (i % 7) as u32,
        })
        .collect();
    s.write(|w| w.append_history(&rows)).unwrap();
    let newest = 1_600_000_000 + 999 * 86_400 / 3;
    for (label, cutoff) in [
        ("all time", i64::MIN),
        ("365 days", newest - 365 * 86_400),
        ("90 days", newest - 90 * 86_400),
        ("30 days", newest - 30 * 86_400),
    ] {
        let t = std::time::Instant::now();
        let r = s.churn_since(cutoff).unwrap();
        println!(
            "churn_since {label}: {} files in {:.1} ms",
            r.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
    }
    let bytes: u64 = s
        .table_bytes()
        .unwrap()
        .iter()
        .filter(|(n, _)| n == "history" || n == "history_file")
        .map(|(_, b)| b)
        .sum();
    println!("history + history_file: {bytes} bytes for 1,000,000 rows");
}

/// #558: `blame_owners` over 100,000 blamed files with three authors each
/// (`cargo test --release -p atlas-graph --test history -- --ignored
/// --nocapture`). Prints the time; asserts only the row count.
#[test]
#[ignore = "timing"]
fn time_blame_owners_at_100k_files() {
    const FILES: u64 = 100_000;
    let mut s = store_with(1..=FILES);
    s.write(|w| {
        for f in 1..=FILES {
            let k = (f % 7) as u32;
            w.replace_blame(NodeId(f), &[(1 + k, 40), (2 + k, 25), (3 + k, 5)])?;
        }
        Ok(())
    })
    .unwrap();
    let t = std::time::Instant::now();
    let owners = s.blame_owners().unwrap();
    let first = t.elapsed();
    let t = std::time::Instant::now();
    let again = s.blame_owners().unwrap();
    let second = t.elapsed();
    assert_eq!(
        (owners.len(), again.len()),
        (FILES as usize, FILES as usize)
    );
    println!(
        "blame_owners: {FILES} files, 300000 rows: {:.1} ms first, {:.1} ms again",
        first.as_secs_f64() * 1e3,
        second.as_secs_f64() * 1e3
    );
}

#[test]
fn summaries_over_a_set_of_files() {
    let mut s = store();
    s.write(|w| {
        w.replace_authors(&[
            (1, "Author A", "a@example.invalid"),
            (2, "Author B", "b@example.invalid"),
        ])?;
        w.append_history(&[
            row(A, 300, 1, 5, 1),
            row(A, 100, 2, 10, 0),
            row(C, 200, 1, 1, 1),
        ])?;
        w.replace_blame(A, &[(1, 30), (2, 10)])?;
        w.replace_blame(C, &[(1, 5)])
    })
    .unwrap();
    let mut h = s.file_histories(&[A, B, C]).unwrap();
    h.sort_by_key(|f| f.file.as_i64());
    let got: Vec<(NodeId, u32, i64, i64)> = h
        .iter()
        .map(|f| (f.file, f.commits, f.first, f.last))
        .collect();
    // B has no history and is left out; C's id is negative in SQL.
    assert_eq!(got, vec![(C, 1, 200, 200), (A, 2, 100, 300)]);
    let t = s.author_totals(&[A, C]).unwrap();
    assert_eq!(
        t.iter()
            .map(|x| (x.author, x.commits, x.lines))
            .collect::<Vec<_>>(),
        vec![(1, 2, 35), (2, 1, 10)]
    );
    assert_eq!(s.author_totals(&[B]).unwrap(), vec![]);
    assert_eq!(
        s.author_names(&[2, 1, 9])
            .unwrap()
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>(),
        [(1, "Author A".to_owned()), (2, "Author B".to_owned())]
            .into_iter()
            .collect()
    );
    // More files than one chunk.
    let many: Vec<NodeId> = (0..1200)
        .map(|i| NodeId(0x10_0000 + i))
        .chain([A])
        .collect();
    assert_eq!(s.file_histories(&many).unwrap().len(), 1);
}
