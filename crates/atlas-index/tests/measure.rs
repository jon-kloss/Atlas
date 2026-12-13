//! The measure stage (story #312): stored metrics against hand-computed
//! values, idempotence, thread counts, stale and cleared metrics.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{MetricKey, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::measure::{self, MeasureSummary};
use atlas_index::{IndexOptions, LinkOptions, clear_links, dump_string, index_cold, index_links};

/// A crate: `lib` declares and calls a, b, c; `a` calls `b`; `b` and `c`
/// call each other (a cycle); `d` and `e` hold no calls from outside (the
/// resolver still links them from `lib`); `lone.py` has no caller, only a
/// private function.
fn write_repo(root: &Path) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    let w = |p: &str, s: &str| std::fs::write(root.join(p), s).unwrap();
    w(
        "Cargo.toml",
        "[package]\nname = \"m\"\nversion = \"0.1.0\"\n",
    );
    w(
        "src/lib.rs",
        "mod a;\nmod b;\nmod c;\npub fn top() { a::alpha(); b::beta(); c::gamma(); }\n",
    );
    w("src/a.rs", "pub fn alpha() { crate::b::beta(); }\n");
    w("src/b.rs", "pub fn beta() { crate::c::gamma(); }\n");
    w("src/c.rs", "pub fn gamma() { crate::b::beta(); }\n");
    w("src/d.rs", "fn lonely() {}\nfn also() { lonely(); }\n");
    w("src/e.rs", "pub fn shown() {}\n");
    w("lone.py", "def _quiet():\n    pass\n");
}

fn index(root: &Path, store: &mut Store, threads: usize) -> MeasureSummary {
    let opts = IndexOptions {
        threads,
        refs: true,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &AtomicBool::new(false)).expect("index");
    let lopts = LinkOptions {
        threads,
        ..LinkOptions::new()
    };
    index_links(&lopts, store, &|_| {}, &AtomicBool::new(false))
        .expect("links")
        .measure
        .map(|m| *m)
        .expect("measured")
}

fn value(store: &Store, path: &str, key: MetricKey) -> Option<f64> {
    let id = store
        .node_by_path(&RepoPath::try_from(path).unwrap(), NodeKind::File)
        .unwrap()
        .unwrap_or_else(|| panic!("{path} not indexed"))
        .id;
    store
        .metrics(key)
        .unwrap()
        .into_iter()
        .find(|(n, _)| *n == id)
        .map(|(_, v)| v)
}

fn setup(threads: usize) -> (tempfile::TempDir, Store, MeasureSummary) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_repo(&root);
    let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
    let s = index(&root, &mut store, threads);
    (tmp, store, s)
}

#[test]
fn stored_values_equal_hand_computed_values() {
    let (_tmp, store, s) = setup(2);
    // reach: who depends on the file, directly or through others.
    for (path, reach) in [
        ("src/lib.rs", 0.0),
        ("src/a.rs", 1.0),
        ("src/b.rs", 3.0),
        ("src/c.rs", 3.0),
        ("src/d.rs", 1.0),
        ("src/e.rs", 1.0),
        ("lone.py", 0.0),
    ] {
        assert_eq!(value(&store, path, MetricKey::Reach), Some(reach), "{path}");
    }
    for (path, fan_in, fan_out) in [
        ("src/lib.rs", None, Some(5.0)),
        ("src/a.rs", Some(1.0), Some(1.0)),
        ("src/b.rs", Some(3.0), Some(1.0)),
        ("src/c.rs", Some(2.0), Some(1.0)),
        ("src/d.rs", Some(1.0), None),
        ("lone.py", None, None),
    ] {
        assert_eq!(value(&store, path, MetricKey::FanIn), fan_in, "{path} in");
        assert_eq!(
            value(&store, path, MetricKey::FanOut),
            fan_out,
            "{path} out"
        );
    }
    assert_eq!(value(&store, "src/b.rs", MetricKey::CycleSize), Some(2.0));
    assert_eq!(value(&store, "src/c.rs", MetricKey::CycleSize), Some(2.0));
    assert_eq!(value(&store, "src/a.rs", MetricKey::CycleSize), None);
    assert_eq!(
        value(&store, "src/b.rs", MetricKey::Hub),
        None,
        "fewer than 20"
    );
    // lone.py: no caller, nothing exported: unused. d.rs is imported by lib.
    // lib.rs: entry file, exempt.
    assert_eq!(value(&store, "lone.py", MetricKey::Unused), Some(2.0));
    for p in ["src/d.rs", "src/e.rs", "src/lib.rs", "src/a.rs", "src/b.rs"] {
        assert_eq!(value(&store, p, MetricKey::Unused), None, "{p}");
    }
    assert_eq!((s.cycles, s.hubs, s.unused_files), (1, 0, 1));
    // `also` and `_quiet` are private and never called; `lonely` is called
    // by `also`.
    assert_eq!(s.unused_symbols, 2, "{s:?}");
    let marks = measure::stored_landmarks(&store).unwrap();
    assert_eq!(marks.len(), 8, "every file (Cargo.toml too) when under ten");
    assert!(measure::is_current(&store).unwrap());
}

#[test]
fn a_second_run_and_other_thread_counts_give_identical_metrics() {
    let (tmp, mut store, _) = setup(1);
    let before = dump_string(&store).unwrap();
    assert!(before.contains("Reach="));
    let opts = LinkOptions::new();
    index_links(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(dump_string(&store).unwrap(), before);
    for threads in [2, 4] {
        let s = measure::measure(&mut store, threads).unwrap();
        assert_eq!(s.threads, threads);
        assert_eq!(dump_string(&store).unwrap(), before, "threads {threads}");
    }
    let root = tmp.path().join("again");
    write_repo(&root);
    let mut other = Store::in_memory().unwrap();
    index(&root, &mut other, 3);
    // The same repository in another folder, another thread count.
    assert_eq!(
        dump_string(&other).unwrap().replace("again", "repo"),
        before.replace("again", "repo")
    );
}

#[test]
fn metrics_go_stale_and_are_cleared_with_the_links() {
    let (_tmp, mut store, _) = setup(2);
    assert!(measure::is_current(&store).unwrap());
    measure::bump_links_version(&mut store).unwrap();
    assert!(!measure::is_current(&store).unwrap(), "links changed");
    measure::measure(&mut store, 1).unwrap();
    assert!(measure::is_current(&store).unwrap());
    clear_links(&mut store).unwrap();
    assert!(!measure::is_current(&store).unwrap());
    assert!(store.metrics(MetricKey::Reach).unwrap().is_empty());
    assert!(measure::stored_landmarks(&store).unwrap().is_empty());
}

#[test]
fn measure_can_be_turned_off() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_repo(&root);
    let mut store = Store::in_memory().unwrap();
    let opts = IndexOptions {
        refs: true,
        ..IndexOptions::new(&root)
    };
    index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
    let l = LinkOptions {
        measure: false,
        ..LinkOptions::new()
    };
    let s = index_links(&l, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert!(s.measure.is_none());
    assert!(store.metrics(MetricKey::Reach).unwrap().is_empty());
}

/// Bug #395, end to end: a function passed as a value and a method called
/// on a value the resolver cannot type are possibly unused, not unused; a
/// function nothing names stays unused.
#[test]
fn mentions_make_symbols_possibly_unused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let w = |p: &str, s: &str| std::fs::write(root.join(p), s).unwrap();
    w(
        "Cargo.toml",
        "[package]\nname = \"m\"\nversion = \"0.1.0\"\n",
    );
    w("src/lib.rs", "mod f;\npub fn top() -> usize { f::run() }\n");
    w(
        "src/f.rs",
        "struct Strat;
impl Strat {
    fn probe(&self) -> bool { true }
}
pub fn run() -> usize {
    let all = make();
    let n = all.iter().filter(|s| s.probe()).count();
    let parsed: Vec<usize> = [\"1\"].iter().map(parse_one).collect();
    n + parsed[0]
}
fn make() -> Vec<Strat> { Vec::new() }
fn parse_one(s: &&str) -> usize { s.len() }
fn really_unused() {}
",
    );
    let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
    index(&root, &mut store, 1);
    let mut got: Vec<(String, f64)> = store
        .unused_symbols()
        .unwrap()
        .into_iter()
        .map(|(id, level)| (store.node(id).unwrap().unwrap().name, level.value()))
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let probe = got.iter().find(|(n, _)| n == "Strat::probe").map(|x| x.1);
    assert_ne!(probe, Some(2.0), "{got:?}");
    let want = |n: &str| got.iter().find(|(x, _)| x == n).map(|x| x.1);
    assert_eq!(want("parse_one"), Some(1.0), "{got:?}");
    assert_eq!(want("really_unused"), Some(2.0), "{got:?}");
}
