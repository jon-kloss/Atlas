//! Bug #595: the Rust resolver gives the same edges through the index's
//! resolve stage (and the incremental path) as through `resolve_all`, where
//! the referencing file's own bindings are in the `Repo`. The resolve stage
//! builds its `Repo` with the bindings `prepare` reads only, so a step that
//! read the referencing file from the `Repo` saw no receiver binding and let
//! a method call reach a free function.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_core::{Confidence, EdgeKind, NodeId, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{
    IndexOptions, IndexSession, LinkOptions, SessionOptions, index_cold, index_links,
};
use atlas_walk::ChangeBatch;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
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

/// Cold index with references, then the resolve stage.
fn index(root: &Path, db: &Path) -> Store {
    let mut store = Store::create(db).unwrap();
    let opts = IndexOptions {
        threads: 2,
        refs: true,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).expect("index");
    let lopts = LinkOptions {
        threads: 2,
        ..LinkOptions::new()
    };
    index_links(&lopts, &mut store, &|_| {}, &AtomicBool::new(false)).expect("links");
    store
}

/// The node named `path#qualified` (a symbol) or `path` (a file).
fn id_of(name: &str) -> NodeId {
    match name.split_once('#') {
        Some((p, q)) => NodeId::derive(&rp(p), q, NodeKind::Symbol),
        None => NodeId::derive(&rp(name), "", NodeKind::File),
    }
}

/// The scratch crate of the bug: method calls whose receiver is a bound
/// parameter, and a free function (or a method only a macro defines) of
/// the same name.
fn write_scratch(root: &Path) {
    put(root, "Cargo.toml", "[package]\nname = \"scratch\"\n");
    put(root, "src/lib.rs", "pub mod f;\npub mod g;\n");
    put(
        root,
        "src/f.rs",
        "pub fn only(){}\npub struct Z;\npub fn u(z:&Z){ z.only(); }\n",
    );
    put(
        root,
        "src/g.rs",
        "macro_rules! gen { () => { impl M { pub fn made(&self) {} } } }\n\
         pub struct M;\ngen!();\npub fn made(){}\npub fn v(m:&M){ m.made(); }\n",
    );
}

/// Calls edges, as `src -> dst Confidence`.
fn calls(store: &Store, names: &HashMap<NodeId, &str>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::Calls {
                let n = |id: NodeId| names.get(&id).map_or(format!("{id:?}"), |s| s.to_string());
                out.insert(format!("{} -> {} {:?}", n(e.src), n(e.dst), e.confidence));
            }
        })
        .unwrap();
    out
}

fn scratch_names() -> HashMap<NodeId, &'static str> {
    [
        "src/f.rs#only",
        "src/f.rs#u",
        "src/f.rs#Z::only",
        "src/g.rs#made",
        "src/g.rs#v",
    ]
    .into_iter()
    .map(|n| (id_of(n), n))
    .collect()
}

#[test]
fn method_calls_do_not_reach_free_functions_through_the_resolve_stage() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_scratch(&root);
    let store = index(&root, &tmp.path().join("index.db"));
    let got = calls(&store, &scratch_names());
    assert!(got.is_empty(), "no method call reaches a free fn: {got:?}");
}

#[test]
fn method_calls_do_not_reach_free_functions_after_an_edit() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_scratch(&root);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(tmp.path().join("cache")),
        watch: false,
        links: true,
        // Every resolve on the kept state is compared with a fresh build.
        link_check: true,
        ..SessionOptions::new(&root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_links();
    let names = scratch_names();
    let got = s.with_store(|st| calls(st, &names)).unwrap();
    assert!(got.is_empty(), "on open: {got:?}");

    // A method of that name appears: the call reaches it, not the free fn.
    put(
        &root,
        "src/f.rs",
        "pub fn only(){}\npub struct Z;\nimpl Z { pub fn only(&self){} }\n\
         pub fn u(z:&Z){ z.only(); }\n",
    );
    let batch = |p: &str| ChangeBatch {
        changed: vec![rp(p)],
        ..ChangeBatch::default()
    };
    s.apply_batch(batch("src/f.rs")).unwrap();
    s.wait_for_links();
    let got = s.with_store(|st| calls(st, &names)).unwrap();
    let want: BTreeSet<String> = ["src/f.rs#u -> src/f.rs#Z::only Resolved".to_owned()].into();
    assert_eq!(got, want, "with the method");

    // And gone again: nothing, as on open.
    put(
        &root,
        "src/f.rs",
        "pub fn only(){}\npub struct Z;\n\npub fn u(z:&Z){ z.only(); }\n",
    );
    s.apply_batch(batch("src/f.rs")).unwrap();
    s.wait_for_links();
    let got = s.with_store(|st| calls(st, &names)).unwrap();
    assert!(got.is_empty(), "without the method: {got:?}");
}

/// Edges of the index at `root` that are not in `expected` (the resolver
/// harness's rendering, `Kind Confidence src -> dst xN` per line up to the
/// first empty one), and lines of `expected` the index does not have, each
/// line counted as often as it occurs. Nodes print as the harness prints
/// them, `path#qualified` or `path`, so `#[cfg]` variants of one name print
/// alike. The Tests edges the measure stage adds are left out.
fn differences(root: &Path, db: &Path, expected: &str) -> (Vec<String>, Vec<String>) {
    let mut want: Vec<String> = expected
        .lines()
        .take_while(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    assert!(!want.is_empty());
    let store = index(root, db);
    let mut names: HashMap<NodeId, String> = HashMap::new();
    let mut name = |id: NodeId| -> String {
        names
            .entry(id)
            .or_insert_with(|| {
                let r = store.node(id).unwrap().expect("edge ends are nodes");
                let p = String::from_utf8_lossy(r.path.as_bytes()).into_owned();
                match r.kind {
                    NodeKind::Symbol => format!("{p}#{}", r.name),
                    _ => p,
                }
            })
            .clone()
    };
    let mut rows = Vec::new();
    store.for_each_edge(|e| rows.push(e)).unwrap();
    let mut got: Vec<String> = rows
        .into_iter()
        .filter(|e| e.kind != EdgeKind::Tests)
        .map(|e| {
            format!(
                "{:?} {:?} {} -> {} x{}",
                e.kind,
                e.confidence,
                name(e.src),
                name(e.dst),
                e.count
            )
        })
        .collect();
    got.sort();
    want.sort();
    (minus(&got, &want), minus(&want, &got))
}

/// Lines of sorted `a` not matched by a line of sorted `b`, as multisets.
fn minus(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut j = 0;
    for x in a {
        while j < b.len() && b[j] < *x {
            j += 1;
        }
        if j < b.len() && b[j] == *x {
            j += 1;
        } else {
            out.push(x.clone());
        }
    }
    out
}

/// The resolver fixture through the index gives the edges its harness
/// gives (`crates/atlas-resolve/tests/fixtures/rust_ws/expected.edges.txt`,
/// from `resolve_all`).
#[test]
fn resolve_stage_gives_the_resolver_harness_edges_on_the_rust_fixture() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let fixture = repo_root().join("crates/atlas-resolve/tests/fixtures/rust_ws");
    copy_tree(&fixture, &root);
    std::fs::remove_file(root.join("expected.edges.txt")).unwrap();
    let expected = std::fs::read_to_string(fixture.join("expected.edges.txt")).unwrap();
    let db = tmp.path().join("index.db");
    let (only_index, only_harness) = differences(&root, &db, &expected);
    // b.shape().area() has one interface method and four possible targets.
    let store = Store::open(&db).unwrap();
    let src = id_of("core-lib/src/chains.rs#chain_through_trait");
    let all = store.calls_from(src, Confidence::Possible, 10).unwrap();
    assert_eq!(all.ordered.len(), 2);
    let targets = &all.ordered[1].candidates;
    assert_eq!(targets.len(), 5);
    let direct = store.calls_from(src, Confidence::Likely, 10).unwrap();
    assert_eq!(direct.ordered[1].candidates.len(), 1);
    assert_eq!(
        direct.ordered[1].candidates[0].dst,
        id_of("core-lib/src/shapes/mod.rs#Area::area")
    );
    for t in targets
        .iter()
        .filter(|t| t.confidence == Confidence::Possible)
    {
        let reverse = store.calls_to(t.dst, Confidence::Likely, 100).unwrap();
        assert!(reverse.ordered.iter().all(|s| s.src != src));
    }
    let cut = store.calls_from(src, Confidence::Possible, 3).unwrap();
    assert!(cut.truncated);
    assert_eq!(cut.ordered, all.ordered[..1]);
    assert!(
        only_index.is_empty() && only_harness.is_empty(),
        "only through the index: {only_index:#?}\nonly in the harness: {only_harness:#?}"
    );
}

/// The same on ripgrep and tokio, against the harness's dump of each
/// (`ATLAS_RUST_DUMP=<dir> cargo test --release -p atlas-resolve --test rust
/// measure_on_test_repositories -- --ignored`), with `ATLAS_TEST_REPOS` and
/// `ATLAS_RUST_DUMP` set. Only Rust files' edges are compared: the harness
/// reads nothing else. Prints the differences and fails on any.
#[test]
#[ignore]
fn resolve_stage_gives_the_resolver_harness_edges_on_test_repositories() {
    let (Some(base), Some(dumps)) = (
        std::env::var_os("ATLAS_TEST_REPOS"),
        std::env::var_os("ATLAS_RUST_DUMP"),
    ) else {
        panic!("set ATLAS_TEST_REPOS and ATLAS_RUST_DUMP");
    };
    let mut failed = false;
    for name in ["ripgrep", "tokio"] {
        let tmp = tempfile::tempdir().unwrap();
        let expected =
            std::fs::read_to_string(Path::new(&dumps).join(format!("{name}.edges.txt"))).unwrap();
        let (only_index, only_harness) = differences(
            &Path::new(&base).join(name),
            &tmp.path().join("index.db"),
            &expected,
        );
        // Edges from files the harness does not read (no Rust source).
        let only_index: Vec<String> = only_index
            .into_iter()
            .filter(|l| l.split(' ').nth(2).is_some_and(|s| s.contains(".rs")))
            .collect();
        println!(
            "== {name}: {} edges only through the index, {} only in the harness",
            only_index.len(),
            only_harness.len()
        );
        for l in only_index.iter().take(20) {
            println!("index only: {l}");
        }
        for l in only_harness.iter().take(20) {
            println!("harness only: {l}");
        }
        failed |= !(only_index.is_empty() && only_harness.is_empty());
    }
    assert!(!failed, "the index and the harness differ");
}
