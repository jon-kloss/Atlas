//! The resolve stage (story #301): the fixture golden with links, thread
//! counts, idempotence, deleted files and cancelling.
//!
//! `ATLAS_BLESS=1` rewrites `testdata/golden/fixture-repo-links.dump.txt`;
//! explain any difference in the pull request.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::NodeId;
use atlas_graph::Store;
use atlas_index::{
    IndexOptions, LinkEvent, LinkOptions, LinkPass, LinkSummary, dump_string, index_cold,
    index_links, is_cancelled,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golden_path() -> PathBuf {
    repo_root().join("testdata/golden/fixture-repo-links.dump.txt")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

fn cold(root: &Path, store: &mut Store, threads: usize) {
    let opts = IndexOptions {
        threads,
        refs: true,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &AtomicBool::new(false)).expect("index");
}

fn links(store: &mut Store, threads: usize, batch: usize) -> LinkSummary {
    let opts = LinkOptions {
        threads,
        batch_files: batch,
        ..LinkOptions::new()
    };
    index_links(&opts, store, &|_| {}, &AtomicBool::new(false)).expect("links")
}

/// A Rust crate whose files call each other, so the fallbacks give edges
/// across files.
fn write_calls_repo(root: &Path) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"calls\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        "mod a;\nmod b;\nmod c;\npub fn top() { a::alpha(); b::beta(); }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/a.rs"),
        "pub struct Thing;\npub fn alpha() -> Thing { crate::b::beta(); gamma(); Thing }\n\
         fn gamma() {}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/b.rs"),
        "pub fn beta() { crate::c::delta(); }\npub fn takes(_t: crate::a::Thing) {}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("src/c.rs"),
        "pub fn delta() { super::b::beta(); }\npub fn more() -> u32 { delta(); 1 }\n",
    )
    .unwrap();
}

/// A store in a temporary folder (a file, so the parse cache has a reader).
fn file_store(tmp: &Path) -> Store {
    Store::create(&tmp.join("index.db")).unwrap()
}

#[test]
fn fixture_links_match_committed_dump() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fixture-repo");
    copy_tree(&repo_root().join("testdata/fixture-repo"), &root);
    let mut store = Store::in_memory().unwrap();
    cold(&root, &mut store, 2);
    let s = links(&mut store, 2, 2_000);
    assert!(s.edges > 0, "the fixture has resolvable references: {s:?}");
    let got = dump_string(&store).unwrap();
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(golden_path(), &got).unwrap();
    }
    let want = std::fs::read_to_string(golden_path())
        .expect("committed links dump (ATLAS_BLESS=1 writes it)");
    if got != want {
        for (i, (a, b)) in got.lines().zip(want.lines()).enumerate() {
            if a != b {
                panic!("first difference at line {}:\n got: {a}\nwant: {b}", i + 1);
            }
        }
        panic!("dumps differ in length");
    }
}

#[test]
fn output_does_not_depend_on_threads_or_batches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    let mut dumps = Vec::new();
    for (threads, batch) in [(1, 2_000), (8, 2_000), (3, 1), (8, 2)] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = file_store(dir.path());
        cold(&root, &mut store, threads);
        let s = links(&mut store, threads, batch);
        assert!(s.edges >= 5, "{s:?}");
        assert_eq!(s.stale, 0);
        assert_eq!(s.manifests, 1, "the crate's Cargo.toml");
        dumps.push(dump_string(&store).unwrap());
    }
    for d in &dumps[1..] {
        assert_eq!(d, &dumps[0]);
    }
    assert!(dumps[0].contains("\nsite "));
}

/// Count every row change of the link tables from now on.
fn watch_link_tables(store: &Store) {
    let c = store.raw_connection();
    c.execute_batch("CREATE TEMP TABLE changed (n INTEGER); INSERT INTO changed VALUES (0);")
        .unwrap();
    for t in [
        "edge",
        "edge_site",
        "call_site",
        "call_revision",
        "ref_name",
    ] {
        for op in ["INSERT", "UPDATE", "DELETE"] {
            c.execute_batch(&format!(
                "CREATE TEMP TRIGGER watch_{t}_{op} AFTER {op} ON main.{t} \
                 BEGIN UPDATE changed SET n = n + 1; END;"
            ))
            .unwrap();
        }
    }
}

fn changed(store: &Store) -> i64 {
    store
        .raw_connection()
        .query_row("SELECT n FROM temp.changed", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn a_second_run_changes_no_row() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    let mut store = file_store(tmp.path());
    cold(&root, &mut store, 2);
    let first = links(&mut store, 2, 2_000);
    assert!(first.files_written > 0);
    let before = dump_string(&store).unwrap();
    watch_link_tables(&store);
    let second = links(&mut store, 2, 2_000);
    assert_eq!(changed(&store), 0, "rows of the link tables changed");
    assert_eq!(second.files_written, 0);
    assert_eq!(second.edges, first.edges);
    assert_eq!(second.sites, first.sites);
    assert_eq!(dump_string(&store).unwrap(), before);
    // The references came from the cache entry the cold index wrote.
    assert_eq!(second.cache_misses, 0, "{second:?}");
}

fn site_files(store: &Store) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    store
        .for_each_site(|s| {
            out.insert(s.file);
        })
        .unwrap();
    out
}

fn ref_name_files(store: &Store) -> BTreeSet<i64> {
    let c = store.raw_connection();
    // A row whose file number is not stored shows as -1.
    let mut st = c
        .prepare(
            "SELECT DISTINCT coalesce(n.hash, -1) FROM ref_name r LEFT JOIN node n ON n.id = r.file",
        )
        .unwrap();
    st.query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn deleting_a_file_leaves_no_edge_that_names_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    let mut store = file_store(tmp.path());
    cold(&root, &mut store, 2);
    links(&mut store, 2, 2_000);
    let gone = store
        .node_by_path(
            &atlas_core::RepoPath::from_bytes(b"src/c.rs".to_vec()).unwrap(),
            atlas_core::NodeKind::File,
        )
        .unwrap()
        .expect("c.rs indexed");
    let mut gone_ids: BTreeSet<NodeId> = store
        .symbols_of(gone.id)
        .unwrap()
        .iter()
        .map(|r| r.id)
        .collect();
    gone_ids.insert(gone.id);
    assert!(site_files(&store).contains(&gone.id));
    let mut named = 0;
    store
        .for_each_edge(|e| {
            if gone_ids.contains(&e.src) || gone_ids.contains(&e.dst) {
                named += 1;
            }
        })
        .unwrap();
    assert!(named > 0, "c.rs takes part in edges before");

    std::fs::remove_file(root.join("src/c.rs")).unwrap();
    cold(&root, &mut store, 2);
    let s = links(&mut store, 2, 2_000);
    assert_eq!(s.deleted_files, 1);
    let mut named = Vec::new();
    store
        .for_each_edge(|e| {
            if gone_ids.contains(&e.src) || gone_ids.contains(&e.dst) {
                named.push(e);
            }
        })
        .unwrap();
    assert!(named.is_empty(), "edges still name c.rs: {named:?}");
    store
        .for_each_site(|x| {
            assert!(!gone_ids.contains(&x.file) && !gone_ids.contains(&x.src));
            assert!(!gone_ids.contains(&x.dst));
        })
        .unwrap();
    assert!(!ref_name_files(&store).contains(&gone.id.as_i64()));
    no_dangling_numbers(&store);
}

/// No link row names a node number the store does not hold (story #385:
/// the typed reads leave such rows out, so they are counted raw).
fn no_dangling_numbers(store: &Store) {
    let c = store.raw_connection();
    for (what, sql) in [
        (
            "edge",
            "SELECT count(*) FROM edge WHERE src NOT IN (SELECT id FROM node) \
                  OR dst NOT IN (SELECT id FROM node)",
        ),
        (
            "edge_site",
            "SELECT count(*) FROM edge_site WHERE src NOT IN (SELECT id FROM node) \
                       OR dst NOT IN (SELECT id FROM node) OR file NOT IN (SELECT id FROM node)",
        ),
        (
            "call_site",
            "SELECT count(*) FROM call_site WHERE src NOT IN (SELECT id FROM node) \
                       OR dst NOT IN (SELECT id FROM node) OR file NOT IN (SELECT id FROM node) \
                       OR projected_src NOT IN (SELECT id FROM node)",
        ),
        (
            "call_revision",
            "SELECT count(*) FROM call_revision WHERE file NOT IN (SELECT id FROM node)",
        ),
        (
            "ref_name",
            "SELECT count(*) FROM ref_name WHERE file NOT IN (SELECT id FROM node)",
        ),
    ] {
        let n: i64 = c.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0, "{what} rows name numbers no node has");
    }
}

/// Every site has its edge and every resolver edge at least one site.
fn consistent(store: &Store) {
    let c = store.raw_connection();
    let orphan_sites: i64 = c
        .query_row(
            "SELECT count(*) FROM edge_site s WHERE NOT EXISTS \
             (SELECT 1 FROM edge e WHERE e.src = s.src AND e.dst = s.dst AND e.kind = s.kind)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let bare_edges: i64 = c
        .query_row(
            "SELECT count(*) FROM edge e WHERE NOT EXISTS \
             (SELECT 1 FROM edge_site s WHERE e.src = s.src AND e.dst = s.dst AND e.kind = s.kind)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((orphan_sites, bare_edges), (0, 0));
}

#[test]
fn cancelling_keeps_whole_batches_only() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    let mut store = file_store(tmp.path());
    cold(&root, &mut store, 2);

    // The full result, for comparison.
    let full_dir = tempfile::tempdir().unwrap();
    let mut full = file_store(full_dir.path());
    cold(&root, &mut full, 2);
    links(&mut full, 2, 2_000);
    let full_dump = dump_string(&full).unwrap();
    let sites_of = |d: &str| {
        d.lines()
            .filter(|l| l.starts_with("site ") || l.starts_with("edge "))
            .count()
    };

    let cancel = AtomicBool::new(false);
    let batches = std::cell::Cell::new(0);
    let events = |e: LinkEvent| {
        if let LinkEvent::Progress {
            pass: LinkPass::Resolve,
            ..
        } = e
        {
            batches.set(batches.get() + 1);
            if batches.get() == 2 {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    };
    let opts = LinkOptions {
        threads: 2,
        batch_files: 2,
        ..LinkOptions::new()
    };
    let err = index_links(&opts, &mut store, &events, &cancel).unwrap_err();
    assert!(is_cancelled(&err), "{err}");
    assert_eq!(batches.get(), 2);
    consistent(&store);
    // Files are resolved in path order, two per batch: only the first four
    // (Cargo.toml, src/a.rs, src/b.rs, src/c.rs) can own rows.
    let owners = site_files(&store);
    let lib = store
        .node_by_path(
            &atlas_core::RepoPath::from_bytes(b"src/lib.rs".to_vec()).unwrap(),
            atlas_core::NodeKind::File,
        )
        .unwrap()
        .unwrap();
    assert!(!owners.is_empty());
    assert!(!owners.contains(&lib.id));
    // Finishing afterwards gives the full result.
    links(&mut store, 2, 2);
    consistent(&store);
    assert_eq!(
        sites_of(&dump_string(&store).unwrap()),
        sites_of(&full_dump)
    );
}

#[test]
fn an_empty_store_and_a_store_without_root_are_handled() {
    let mut store = Store::in_memory().unwrap();
    let err = index_links(
        &LinkOptions::new(),
        &mut store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no root"), "{err}");

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("empty");
    std::fs::create_dir_all(&root).unwrap();
    let mut store = Store::in_memory().unwrap();
    cold(&root, &mut store, 1);
    let s = links(&mut store, 1, 2_000);
    assert_eq!((s.files, s.edges, s.sites, s.references), (0, 0, 0, 0));
}

#[test]
fn a_file_changed_after_the_index_is_stale() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    // In memory: no cache reader, so every file is read from disk again.
    let mut store = Store::in_memory().unwrap();
    cold(&root, &mut store, 2);
    std::fs::write(root.join("src/b.rs"), "pub fn changed() {}\n").unwrap();
    let s = links(&mut store, 2, 2_000);
    assert_eq!(s.stale, 1, "{s:?}");
    consistent(&store);
}

#[test]
fn an_edit_after_the_index_resolves_as_indexed_when_cached() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    let mut store = file_store(tmp.path());
    cold(&root, &mut store, 2);
    let before = links(&mut store, 2, 2_000);
    std::fs::write(root.join("src/b.rs"), "pub fn changed() {}\n").unwrap();
    // The cache holds the indexed content: same rows, nothing stale.
    let after = links(&mut store, 2, 2_000);
    assert_eq!((after.stale, after.files_written), (0, 0));
    assert_eq!((after.edges, after.sites), (before.edges, before.sites));
}

#[test]
fn clear_links_removes_every_resolver_row() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_calls_repo(&root);
    let mut store = file_store(tmp.path());
    cold(&root, &mut store, 2);
    let s = links(&mut store, 2, 2_000);
    assert!(s.edges > 0);
    assert!(atlas_index::clear_links(&mut store).unwrap() > 0);
    let d = dump_string(&store).unwrap();
    assert!(
        !d.lines()
            .any(|l| l.starts_with("edge ") || l.starts_with("site "))
    );
    assert!(ref_name_files(&store).is_empty());
    assert_eq!(atlas_index::clear_links(&mut store).unwrap(), 0);
}
