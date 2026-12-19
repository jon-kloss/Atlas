//! Tests edges and `TestsReaching` (story #458): stored values against
//! hand-computed ones, thread counts, the incremental diff and clearing.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{Confidence, EdgeKind, FileKind, MetricKey, NodeFlags, NodeKind, RepoPath};
use atlas_graph::memory::{Graph, Load};
use atlas_graph::{EdgeRow, Store};
use atlas_index::measure::{self, MeasureSummary};
use atlas_index::{IndexOptions, LinkOptions, clear_links, dump_string, index_cold, index_links};

/// `pkg/core.py` is the base; `pkg/util.py` uses it; `pkg/lone.py` is used
/// by `pkg/check.py` only, a test file by its `pytest` import (not by its
/// path). Under `tests/`: `test_util.py` uses `util`; `helpers.py` (a test
/// file by its folder) uses `core`; `test_core.py` uses `helpers` and
/// `core`. `pkg/unused.py` is used by nothing.
fn write_repo(root: &Path) {
    for d in ["pkg", "tests"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let w = |p: &str, s: &str| std::fs::write(root.join(p), s).unwrap();
    w("pkg/__init__.py", "");
    w("pkg/core.py", "def base():\n    return 1\n");
    w(
        "pkg/util.py",
        "from pkg.core import base\n\ndef helper():\n    return base()\n",
    );
    w("pkg/lone.py", "def alone():\n    return 2\n");
    w("pkg/unused.py", "def nobody():\n    return 3\n");
    w(
        "pkg/check.py",
        "import pytest\nfrom pkg.lone import alone\n\ndef test_alone():\n    assert alone() == 2\n",
    );
    w("tests/__init__.py", "");
    w(
        "tests/test_util.py",
        "from pkg.util import helper\n\ndef test_helper():\n    assert helper() == 1\n",
    );
    w(
        "tests/helpers.py",
        "from pkg.core import base\n\ndef make():\n    return base()\n",
    );
    w(
        "tests/test_core.py",
        "from pkg.core import base\nfrom tests.helpers import make\n\n\
         def test_base():\n    assert base() == make()\n",
    );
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

fn setup(threads: usize) -> (tempfile::TempDir, Store, MeasureSummary) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_repo(&root);
    let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
    let s = index(&root, &mut store, threads);
    (tmp, store, s)
}

fn path_of(store: &Store, id: atlas_core::NodeId) -> String {
    String::from_utf8_lossy(store.node(id).unwrap().unwrap().path.as_bytes()).into_owned()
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

fn tests_edges(store: &Store) -> Vec<(String, String, Confidence)> {
    let mut v: Vec<_> = measure::stored_tests_edges(store)
        .unwrap()
        .into_iter()
        .map(|e| (path_of(store, e.src), path_of(store, e.dst), e.confidence))
        .collect();
    v.sort();
    v
}

#[test]
fn stored_values_equal_hand_computed_values() {
    let (_tmp, store, s) = setup(2);
    let edges: Vec<(String, String)> = tests_edges(&store)
        .into_iter()
        .map(|(a, b, c)| {
            assert!(c >= Confidence::Likely, "{a} -> {b}: {c:?}");
            (a, b)
        })
        .collect();
    let want: Vec<(String, String)> = [
        ("pkg/check.py", "pkg/lone.py"),
        ("tests/helpers.py", "pkg/core.py"),
        ("tests/test_core.py", "pkg/core.py"),
        ("tests/test_util.py", "pkg/util.py"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(edges, want, "no edge between two test files, none indirect");
    for e in measure::stored_tests_edges(&store).unwrap() {
        assert_eq!(e.kind, EdgeKind::Tests);
        assert!(e.count >= 1);
    }

    for (path, n) in [
        // test_util through util, helpers and test_core directly.
        ("pkg/core.py", 3.0),
        ("pkg/util.py", 1.0),
        ("pkg/lone.py", 1.0),
        ("pkg/unused.py", 0.0),
        ("pkg/__init__.py", 0.0),
        // A test file reached by another test; itself not counted.
        ("tests/helpers.py", 1.0),
        ("tests/test_core.py", 0.0),
        ("tests/test_util.py", 0.0),
        ("pkg/check.py", 0.0),
    ] {
        assert_eq!(
            value(&store, path, MetricKey::TestsReaching),
            Some(n),
            "{path}"
        );
    }
    assert_eq!(s.test_files, 5, "{s:?}");
    assert_eq!(s.tests_edges, 4);
    // unused.py and the two __init__.py files.
    assert_eq!(s.untested_files, 2, "{s:?}");
}

#[test]
fn other_thread_counts_and_a_second_run_give_identical_dumps() {
    let (_tmp, mut store, _) = setup(1);
    let before = dump_string(&store).unwrap();
    assert!(before.contains("TestsReaching="), "{before}");
    assert!(before.contains(" Tests "), "{before}");
    for threads in [2, 4] {
        measure::measure(&mut store, threads).unwrap();
        assert_eq!(dump_string(&store).unwrap(), before, "threads {threads}");
    }
}

#[test]
fn the_diff_rewrites_tests_edges_only_when_they_changed() {
    let (_tmp, mut store, _) = setup(2);
    let before = dump_string(&store).unwrap();
    let g = Graph::load(&store, Load::Structure).unwrap();
    let (rows, _) = measure::measure_rows(&store, &g, 1).unwrap();
    let d = rows.diff(&measure::stored_measures(&store).unwrap());
    assert!(d.tests_set.is_empty() && d.tests_delete.is_empty());
    assert!(d.set.is_empty() && d.delete.is_empty());

    // Lose one Tests edge and change another: only those two are written.
    let stored = measure::stored_tests_edges(&store).unwrap();
    let changed = EdgeRow {
        count: stored[1].count + 5,
        ..stored[1]
    };
    store
        .write(|w| {
            w.delete_edges_of_kind(EdgeKind::Tests)?;
            w.upsert_edges(&stored[2..])?;
            w.upsert_edges(&[changed])
        })
        .unwrap();
    let d = rows.diff(&measure::stored_measures(&store).unwrap());
    assert!(d.tests_delete.is_empty());
    assert_eq!(d.tests_set, stored[..2].to_vec());
    let v = measure::links_version(&store).unwrap();
    measure::write_measure_diff(&mut store, &d, v).unwrap();
    assert_eq!(dump_string(&store).unwrap(), before);

    // A stray one: it is deleted by key, nothing else is written.
    let stored = measure::stored_tests_edges(&store).unwrap();
    let stray = EdgeRow {
        src: stored[0].dst,
        dst: stored[0].src,
        ..stored[0]
    };
    store.write(|w| w.upsert_edges(&[stray])).unwrap();
    let d = rows.diff(&measure::stored_measures(&store).unwrap());
    assert!(d.tests_set.is_empty());
    assert_eq!(d.tests_delete, vec![(stray.src, stray.dst)]);
    measure::write_measure_diff(&mut store, &d, v).unwrap();
    assert_eq!(dump_string(&store).unwrap(), before);
}

#[test]
fn clearing_the_links_removes_tests_edges_and_counts() {
    let (_tmp, mut store, _) = setup(2);
    assert!(!measure::stored_tests_edges(&store).unwrap().is_empty());
    clear_links(&mut store).unwrap();
    assert!(measure::stored_tests_edges(&store).unwrap().is_empty());
    assert!(store.metrics(MetricKey::TestsReaching).unwrap().is_empty());
}

/// A `/proc/self/status` value in MB (Linux; 0 elsewhere).
fn status_mb(key: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok())
        })
        .map_or(0.0, |kb| kb / 1024.0)
}

/// Reset the peak resident size (`VmHWM`) to the current one (Linux).
fn reset_peak() {
    let _ = std::fs::write("/proc/self/clear_refs", "5");
}

/// The cost of the Tests part of the measure stage: on the synthetic graph
/// of `atlas_graph::synth` (one file in ten a test file) at
/// `ATLAS_TESTS_FILES` files (default 100,000 and 1,000,000), the measure
/// time with and without it; with `ATLAS_TESTS_STORE` set to an index
/// written by `atlas index --links` (it is copied first), the same and the
/// time the store is held by a measure write with and without a rewrite of
/// the Tests edges.
#[test]
#[ignore = "measurement; run with --ignored --nocapture"]
fn measure_cost_of_tests() {
    let threads = 0;
    let sizes: Vec<u32> = std::env::var("ATLAS_TESTS_FILES")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![100_000, 1_000_000]);
    let empty = Store::in_memory().unwrap();
    for files in sizes {
        let g = atlas_graph::synth::synth_graph(files, 7);
        let mut runs = Vec::new();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let (m, s) = measure::measure_rows(&empty, &g, threads).unwrap();
            let total = t.elapsed().as_secs_f64() * 1e3;
            runs.push((
                total,
                s.tests_ms,
                s.test_files,
                m.tests_edges().len(),
                s.threads,
            ));
        }
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (total, tests, tf, te, th) = runs[1];
        // Peak resident growth over the loaded graph: the whole stage, then
        // the Tests part alone (with the components it is given).
        let base = status_mb("VmRSS:");
        reset_peak();
        drop(measure::measure_rows(&empty, &g, threads).unwrap());
        let stage = status_mb("VmHWM:") - base;
        let base = status_mb("VmRSS:");
        reset_peak();
        let comps = atlas_graph::query::scc::components(
            &g,
            &atlas_graph::query::EdgeFilter::dependencies(),
        );
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(th)
            .build()
            .unwrap();
        drop(atlas_index::tests_edges::tests_measure(
            &g,
            &comps,
            &Default::default(),
            &pool,
        ));
        let part = status_mb("VmHWM:") - base;
        println!(
            "{files} synthetic files, {tf} test files, {te} Tests edges, {th} threads: \
             measure {total:.0} ms, of which Tests {tests:.0} ms (without: {:.0} ms, +{:.0}%); \
             peak resident growth over the graph: stage {stage:.0} MB, Tests part with its \
             components {part:.0} MB",
            total - tests,
            100.0 * tests / (total - tests),
        );
    }
    let Ok(src) = std::env::var("ATLAS_TESTS_STORE") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index.sqlite");
    std::fs::copy(&src, &path).unwrap();
    let mut store = Store::open(&path).unwrap();
    measure::measure(&mut store, threads).unwrap();
    let g = Graph::load(&store, Load::Structure).unwrap();
    let t = std::time::Instant::now();
    let (m, s) = measure::measure_rows(&store, &g, threads).unwrap();
    let total = t.elapsed().as_secs_f64() * 1e3;
    let stored = measure::stored_measures(&store).unwrap();
    let d = m.diff(&stored);
    assert!(d.tests_set.is_empty() && d.tests_delete.is_empty());
    let v = measure::links_version(&store).unwrap();
    let (mut plain, mut one, mut rewrite) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..5 {
        plain.push(measure::write_measure_diff(&mut store, &d, v).unwrap());
        let mut d1 = d.clone();
        d1.tests_set = m.tests_edges()[..1].to_vec();
        one.push(measure::write_measure_diff(&mut store, &d1, v).unwrap());
        let e = m.tests_edges()[0];
        let mut d2 = d.clone();
        d2.tests_delete = vec![(e.src, e.dst)];
        rewrite.push(measure::write_measure_diff(&mut store, &d2, v).unwrap());
        // Put it back.
        let mut d3 = d.clone();
        d3.tests_set = vec![e];
        measure::write_measure_diff(&mut store, &d3, v).unwrap();
    }
    let med = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    println!(
        "store: {} files, {} test files, {} Tests edges: measure {total:.0} ms, of which Tests \
         {:.1} ms; store held by the write: median {:.1} ms unchanged Tests edges, {:.1} ms \
         one changed, {:.1} ms one deleted",
        s.files,
        s.test_files,
        m.tests_edges().len(),
        s.tests_ms,
        med(&mut plain),
        med(&mut one),
        med(&mut rewrite)
    );
}

/// Issue #479: a Rust crate whose tests are mostly inline. `a.rs` has a
/// `#[cfg(test)] mod tests` that calls `c.rs`; `d.rs` has inline tests and
/// is also used by `tests/it.rs`; `n.rs` has its test module nested in
/// another module and calls `u.rs` from it; `u.rs` has only a
/// `#[cfg(test)]` helper module (no `#[test]`), which calls `b.rs`;
/// `g.rs` is `#![cfg(test)]` as a whole. `lib.rs` declares `helper.rs`
/// under `#[cfg(test)]`, which flags neither file; `lone.rs` is reached
/// by nothing.
fn write_inline_repo(root: &Path) {
    for d in ["src", "tests"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    let w = |p: &str, s: &str| std::fs::write(root.join(p), s).unwrap();
    w(
        "Cargo.toml",
        "[package]\nname = \"inl\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    w(
        "src/lib.rs",
        "pub mod a;\npub mod b;\npub mod c;\npub mod d;\npub mod e;\npub mod g;\npub mod n;\n\
         pub mod u;\npub mod lone;\n#[cfg(test)]\nmod helper;\n",
    );
    w(
        "src/a.rs",
        "use crate::b::bee;\n\npub fn aye() -> u32 {\n    bee()\n}\n\n#[cfg(test)]\nmod tests {\n    \
         use super::*;\n\n    #[test]\n    fn t() {\n        assert_eq!(aye(), crate::c::see());\n    }\n}\n",
    );
    w("src/b.rs", "pub fn bee() -> u32 {\n    1\n}\n");
    w("src/c.rs", "pub fn see() -> u32 {\n    1\n}\n");
    w(
        "src/d.rs",
        "pub fn dee() -> u32 {\n    crate::e::ee()\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    \
         fn t() {\n        assert_eq!(super::dee(), 1);\n    }\n}\n",
    );
    w("src/e.rs", "pub fn ee() -> u32 {\n    1\n}\n");
    w(
        "src/g.rs",
        "#![cfg(test)]\n\n#[test]\nfn whole() {\n    assert_eq!(crate::e::ee(), 1);\n}\n",
    );
    w(
        "src/n.rs",
        "pub mod outer {\n    pub fn en() -> u32 {\n        3\n    }\n\n    #[cfg(test)]\n    mod tests {\n        \
         #[test]\n        fn t() {\n            assert_eq!(super::en(), crate::u::you());\n        }\n    }\n}\n",
    );
    w(
        "src/u.rs",
        "pub fn you() -> u32 {\n    3\n}\n\n#[cfg(test)]\npub mod testutil {\n    pub fn make() -> u32 {\n        \
         crate::b::bee()\n    }\n}\n",
    );
    w(
        "src/helper.rs",
        "pub fn h() -> u32 {\n    crate::c::see()\n}\n",
    );
    w("src/lone.rs", "pub fn lone() -> u32 {\n    4\n}\n");
    w(
        "tests/it.rs",
        "use inl::d::dee;\n\n#[test]\nfn it() {\n    assert_eq!(dee(), 1);\n}\n",
    );
}

#[test]
fn rust_inline_tests_count_as_test_origins() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write_inline_repo(&root);
    let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
    let s = index(&root, &mut store, 2);

    // File-level #![cfg(test)] makes g.rs a test file. A test module
    // inside a production file leaves it source.
    for p in ["src/a.rs", "src/d.rs", "src/g.rs", "src/n.rs", "src/u.rs"] {
        let id = store
            .node_by_path(&RepoPath::try_from(p).unwrap(), NodeKind::File)
            .unwrap()
            .unwrap();
        let kind = if p == "src/g.rs" {
            FileKind::Test
        } else {
            FileKind::Source
        };
        assert_eq!(id.subkind, kind.into(), "{p}");
        assert_eq!(id.flags.contains(NodeFlags::TEST), p == "src/g.rs");
    }
    let edges: Vec<(String, String)> = tests_edges(&store)
        .into_iter()
        .map(|(a, b, _)| (a, b))
        .collect();
    let want: Vec<(String, String)> = [
        // From the test function only: a.rs -> b.rs is the file's own call.
        ("src/a.rs", "src/c.rs"),
        ("src/g.rs", "src/e.rs"),
        ("src/n.rs", "src/u.rs"),
        ("src/u.rs", "src/b.rs"),
        ("tests/it.rs", "src/d.rs"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(edges, want);

    for (path, n) in [
        // Itself.
        ("src/a.rs", 1.0),
        // a.rs, by its test module.
        ("src/c.rs", 1.0),
        // a.rs through its own code, u.rs by its helper module, n.rs
        // through u.rs.
        ("src/b.rs", 3.0),
        // Itself and tests/it.rs.
        ("src/d.rs", 2.0),
        // d.rs, tests/it.rs through d.rs, g.rs.
        ("src/e.rs", 3.0),
        // A test file does not count itself.
        ("src/g.rs", 0.0),
        ("src/n.rs", 1.0),
        // Itself and n.rs.
        ("src/u.rs", 2.0),
        // Declared under #[cfg(test)]: neither it nor lib.rs is an origin.
        ("src/helper.rs", 0.0),
        ("src/lib.rs", 0.0),
        ("src/lone.rs", 0.0),
        ("tests/it.rs", 0.0),
    ] {
        assert_eq!(
            value(&store, path, MetricKey::TestsReaching),
            Some(n),
            "{path}"
        );
    }
    assert_eq!(s.test_files, 2, "{s:?}");
    assert_eq!(s.inline_test_files, 4, "{s:?}");
    // helper.rs, lib.rs, lone.rs and Cargo.toml.
    assert_eq!(s.untested_files, 4, "{s:?}");

    // The same at other thread counts.
    let before = dump_string(&store).unwrap();
    for threads in [1, 4] {
        measure::measure(&mut store, threads).unwrap();
        assert_eq!(dump_string(&store).unwrap(), before, "threads {threads}");
    }
}

/// Neither a disabled function nor one that only exists after expansion
/// should create a test file, an inline origin or a Tests edge (#616).
fn assert_no_test_origin(src: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"guards\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("src/lib.rs"), format!("pub mod dep;\n{src}")).unwrap();
    std::fs::write(root.join("src/dep.rs"), "pub fn f() {}\n").unwrap();
    let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
    let s = index(&root, &mut store, 2);
    assert_eq!(s.test_files, 0, "{s:?}");
    assert_eq!(s.inline_test_files, 0, "{s:?}");
    assert!(tests_edges(&store).is_empty());
    for path in ["src/lib.rs", "src/dep.rs"] {
        assert_eq!(
            value(&store, path, MetricKey::TestsReaching),
            Some(0.0),
            "{path}"
        );
    }
}

#[test]
fn rust_test_under_cfg_not_test_is_disabled() {
    assert_no_test_origin("#[cfg(not(test))] mod real { #[test] fn t() { crate::dep::f(); } }");
}

#[test]
fn rust_macro_generated_tests_are_not_expanded() {
    assert_no_test_origin(
        "macro_rules! make { () => { #[test] fn t() { crate::dep::f(); } } }\n\
         #[cfg(test)] mod tests { make!(); }",
    );
}

/// Issue #479 on the test repositories (`ATLAS_TEST_REPOS`, names in
/// `ATLAS_INLINE_REPOS`, default ripgrep and tokio): parsed non-test Rust
/// files that a test reaches and that none does, without inline origins (as
/// before #479) and with them, and the time to read the inline origins.
#[test]
#[ignore = "measurement; run with --ignored --nocapture"]
fn tested_files_on_test_repositories() {
    let Ok(base) = std::env::var("ATLAS_TEST_REPOS") else {
        panic!("set ATLAS_TEST_REPOS");
    };
    let names = std::env::var("ATLAS_INLINE_REPOS").unwrap_or_else(|_| "ripgrep,tokio".into());
    for name in names.split(',') {
        let root = Path::new(&base).join(name);
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
        index(&root, &mut store, 0);
        let g = Graph::load(&store, Load::Structure).unwrap();
        let comps = atlas_graph::query::scc::components(
            &g,
            &atlas_graph::query::EdgeFilter::dependencies(),
        );
        let pool = rayon::ThreadPoolBuilder::new().build().unwrap();
        let t = std::time::Instant::now();
        let inline = atlas_index::tests_edges::inline_tests(&store).unwrap();
        let read_ms = t.elapsed().as_secs_f64() * 1e3;
        let count = |tm: &atlas_index::tests_edges::TestsMeasure| {
            let (mut tested, mut untested) = (0, 0);
            for n in 0..g.structure_len() as u32 {
                let f = g.flags(n);
                if !g.is_live(n)
                    || g.kind(n) != NodeKind::File
                    || g.lang(n) != atlas_core::Lang::Rust
                    || f.contains(NodeFlags::NOT_PARSED)
                    || f.contains(NodeFlags::TEST)
                {
                    continue;
                }
                if tm.reaching[n as usize] > 0 {
                    tested += 1;
                } else {
                    untested += 1;
                }
            }
            (tested, untested, tm.edges.len())
        };
        let plain = atlas_index::tests_edges::tests_measure(&g, &comps, &Default::default(), &pool);
        let before = count(&plain);
        let tm = atlas_index::tests_edges::tests_measure(&g, &comps, &inline, &pool);
        let after = count(&tm);
        let changed = (0..g.structure_len())
            .filter(|&i| plain.reaching[i] != tm.reaching[i])
            .count();
        println!(
            "{name}: {} test files, {} inline origins ({} edges from test symbols, read in \
             {read_ms:.1} ms); parsed non-test Rust files tested/untested, Tests edges: without \
             inline origins {}/{}, {}; with them {}/{}, {}; {changed} files' counts changed",
            tm.test_files,
            tm.inline_files,
            inline.edges.len(),
            before.0,
            before.1,
            before.2,
            after.0,
            after.1,
            after.2
        );
    }
}

/// Issue #479 changed the measure rules: a store measured by older rules
/// reads as stale until it is measured again, which writes the same dump.
#[test]
fn a_store_measured_by_older_rules_reads_as_stale() {
    let (_tmp, mut store, _) = setup(2);
    assert!(measure::is_current(&store).unwrap());
    let before = dump_string(&store).unwrap();
    for old in [None, Some("1")] {
        store
            .write(|w| match old {
                Some(v) => w.set_meta(measure::MEASURE_RULES_KEY, v),
                None => w.set_meta(measure::MEASURE_RULES_KEY, ""),
            })
            .unwrap();
        assert!(!measure::is_current(&store).unwrap(), "{old:?}");
        assert_eq!(dump_string(&store).unwrap(), before, "not in the dump");
        measure::measure(&mut store, 2).unwrap();
        assert!(measure::is_current(&store).unwrap());
        assert_eq!(dump_string(&store).unwrap(), before);
    }
}
