//! The cold index over a small fixture: expectation dump, determinism,
//! rerun with a git rename, event order, cancellation.
//!
//! The fixture (`tests/fixtures/basic`) is copied to a temporary folder,
//! gets a symlink (Unix only) and a git history with fixed dates made with
//! the `git` binary. Tests that need git print a reason and return when it
//! is missing. `ATLAS_BLESS=1` rewrites `tests/expected/basic.dump`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::{MetricKey, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexEvent, IndexOptions, Stage, dump_string, index_cold, is_cancelled};

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/basic")
}

fn expected_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/expected/basic.dump")
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git_at(dir: &Path, secs: i64, args: &[&str]) {
    let date = format!("@{secs} +0000");
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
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

/// The fixture in `<tmp>/fixture`, with a symlink on Unix and, when asked,
/// a git history of two commits.
fn make_fixture(tmp: &Path, with_git: bool) -> PathBuf {
    let root = tmp.join("fixture");
    copy_tree(&fixture_dir(), &root);
    #[cfg(unix)]
    std::os::unix::fs::symlink("core/src/lib.rs", root.join("link.rs")).unwrap();
    if with_git {
        git_at(&root, T0, &["init", "-q"]);
        git_at(&root, T0, &["add", "README.md", "core", ".atlas"]);
        git_at(&root, T0, &["commit", "-q", "-m", "core"]);
        git_at(&root, T0 + DAY, &["add", "-A"]);
        git_at(&root, T0 + DAY, &["commit", "-q", "-m", "rest"]);
    }
    root
}

fn run(root: &Path, store: &mut Store, threads: usize, batch: usize) -> Vec<IndexEvent> {
    let seen = RefCell::new(Vec::new());
    let opts = IndexOptions {
        threads,
        batch_files: batch,
        ..IndexOptions::new(root)
    };
    index_cold(
        &opts,
        store,
        &|e| seen.borrow_mut().push(e),
        &AtomicBool::new(false),
    )
    .expect("index");
    seen.into_inner()
}

fn dump_of(root: &Path, threads: usize, batch: usize) -> String {
    let mut store = Store::in_memory().unwrap();
    run(root, &mut store, threads, batch);
    dump_string(&store).unwrap()
}

/// Lines that differ by platform: the symlink exists only on Unix, and the
/// commit id depends on the tree, which holds the symlink.
fn portable(dump: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for l in dump.lines() {
        if cfg!(windows) {
            if l.starts_with("node ") {
                skipping = l.contains("path=\"link.rs\"");
            }
            // A node's metrics line belongs to its node.
            if skipping || l.starts_with("meta last_indexed_commit") {
                continue;
            }
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

macro_rules! need_git {
    () => {
        if !git_available() {
            eprintln!("skipped: the git binary is not available");
            return;
        }
    };
}

#[test]
fn fixture_matches_expectation() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let got = dump_of(&root, 2, atlas_index::BATCH_FILES);
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::create_dir_all(expected_path().parent().unwrap()).unwrap();
        std::fs::write(expected_path(), &got).unwrap();
    }
    let want =
        std::fs::read_to_string(expected_path()).expect("expected dump (ATLAS_BLESS=1 writes it)");
    let (got, want) = (portable(&got), portable(&want));
    if got != want {
        for (i, (g, w)) in got.lines().zip(want.lines()).enumerate() {
            if g != w {
                panic!("first difference at line {}:\n got: {g}\nwant: {w}", i + 1);
            }
        }
        panic!(
            "dumps differ in length: got {} lines, want {}",
            got.lines().count(),
            want.lines().count()
        );
    }
}

#[test]
fn fixture_content_is_as_described() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let mut store = Store::in_memory().unwrap();
    run(&root, &mut store, 2, 4);
    let node = |p: &str, k: NodeKind| {
        store
            .node_by_path(&RepoPath::from_bytes(p).unwrap(), k)
            .unwrap()
            .unwrap_or_else(|| panic!("no {k:?} at {p}"))
    };
    // Three units and one nested unit.
    let web = node("web", NodeKind::Unit);
    let extra = node("web/plugins/extra", NodeKind::Unit);
    assert_eq!(node("web/plugins", NodeKind::Module).parent, Some(web.id));
    assert_eq!(extra.parent, Some(node("web/plugins", NodeKind::Module).id));
    for (p, name) in [
        ("core", "core"),
        ("tools", "tools"),
        ("web", "web"),
        ("web/plugins/extra", "extra"),
    ] {
        assert_eq!(node(p, NodeKind::Unit).name, name);
    }
    // Tests by path and by content.
    let checks = node("core/src/checks.rs", NodeKind::File);
    assert_eq!(checks.subkind, atlas_core::FileKind::Test.into());
    assert!(checks.flags.contains(atlas_core::NodeFlags::TEST));
    assert!(
        node("tools/tests/test_main.py", NodeKind::File)
            .flags
            .contains(atlas_core::NodeFlags::TEST)
    );
    // Generated: listed, not parsed.
    let generated = node("web/src/generated/api.ts", NodeKind::File);
    assert!(generated.flags.contains(atlas_core::NodeFlags::GENERATED));
    assert!(generated.flags.contains(atlas_core::NodeFlags::NOT_PARSED));
    assert!(store.symbols_of(generated.id).unwrap().is_empty());
    // Syntax error: flagged, and what parsed is kept.
    let broken = node("tools/tools/broken.py", NodeKind::File);
    assert!(broken.flags.contains(atlas_core::NodeFlags::PARSE_ERRORS));
    assert!(
        store
            .symbols_of(broken.id)
            .unwrap()
            .iter()
            .any(|s| s.name == "fine")
    );
    // Duplicate symbols get distinct ids.
    let lib = node("core/src/lib.rs", NodeKind::File);
    let helpers: Vec<_> = store
        .symbols_of(lib.id)
        .unwrap()
        .into_iter()
        .filter(|s| s.name == "helper")
        .collect();
    assert_eq!(helpers.len(), 2);
    assert_ne!(helpers[0].id, helpers[1].id);
    // Symlink: listed, never parsed.
    #[cfg(unix)]
    {
        let link = node("link.rs", NodeKind::File);
        assert!(link.flags.contains(atlas_core::NodeFlags::SYMLINK));
        assert!(store.symbols_of(link.id).unwrap().is_empty());
    }
    // First-commit times from both commits.
    let times: std::collections::HashMap<_, _> = store
        .metrics(MetricKey::FirstCommitTime)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(times.get(&lib.id), Some(&(T0 as f64)));
    assert_eq!(times.get(&broken.id), Some(&((T0 + DAY) as f64)));
}

#[test]
fn same_input_same_dump_for_1_and_8_threads() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let one_a = dump_of(&root, 1, 3);
    let one_b = dump_of(&root, 1, 3);
    let eight_a = dump_of(&root, 8, 3);
    let eight_b = dump_of(&root, 8, 1000);
    assert_eq!(one_a, one_b);
    assert_eq!(one_a, eight_a);
    assert_eq!(one_a, eight_b);
    // A copy at another place (another temporary folder) gives the same dump.
    let tmp2 = tempfile::tempdir().unwrap();
    let root2 = make_fixture(tmp2.path(), true);
    assert_eq!(one_a, dump_of(&root2, 8, 3));
}

/// Every node's number and the text index's rowids, in number order.
fn numbers_of(root: &Path, threads: usize, batch: usize) -> Vec<(i64, i64)> {
    let mut store = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads,
        batch_files: batch,
        text: true,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).expect("index");
    let c = store.raw_connection();
    let mut v: Vec<(i64, i64)> = c
        .prepare("SELECT id, hash FROM node ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let text: Vec<i64> = c
        .prepare("SELECT id FROM text_index_docsize ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(!text.is_empty());
    v.extend(text.into_iter().map(|t| (t, 0)));
    v
}

/// Story #385: node numbers (and so text rowids) are the same for the same
/// tree at any thread count and batch size, and dense from 1.
#[test]
fn node_numbers_do_not_depend_on_threads_or_batches() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let one = numbers_of(&root, 1, 3);
    assert_eq!(one, numbers_of(&root, 8, 3));
    assert_eq!(one, numbers_of(&root, 8, 1000));
    let nodes: Vec<i64> = one.iter().filter(|x| x.1 != 0).map(|x| x.0).collect();
    assert_eq!(nodes, (1..=nodes.len() as i64).collect::<Vec<_>>());
}

#[test]
fn second_run_over_unchanged_repo_changes_nothing() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let mut store = Store::in_memory().unwrap();
    run(&root, &mut store, 2, 4);
    let first = dump_string(&store).unwrap();
    run(&root, &mut store, 2, 4);
    assert_eq!(first, dump_string(&store).unwrap());
}

#[test]
fn rerun_after_git_rename_keeps_ids_and_adds_alias() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let mut store = Store::create(&tmp.path().join("index.db")).unwrap();
    run(&root, &mut store, 2, 4);
    let old = RepoPath::from_bytes("tools/tools/main.py").unwrap();
    let new = RepoPath::from_bytes("tools/tools/runner.py").unwrap();
    let before = store.node_by_path(&old, NodeKind::File).unwrap().unwrap();
    let mut syms_before: Vec<_> = store
        .symbols_of(before.id)
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.id))
        .collect();
    syms_before.sort();
    assert!(syms_before.len() >= 3, "{syms_before:?}");

    // Rename with a small edit, so only git (not the content hash) pairs it.
    git_at(
        &root,
        T0 + 2 * DAY,
        &["mv", "tools/tools/main.py", "tools/tools/runner.py"],
    );
    let p = root.join("tools/tools/runner.py");
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(
        &p,
        text.replace("Command line entry.", "Command line entry point."),
    )
    .unwrap();
    git_at(&root, T0 + 2 * DAY, &["commit", "-q", "-a", "-m", "rename"]);
    run(&root, &mut store, 2, 4);

    assert!(store.node_by_path(&old, NodeKind::File).unwrap().is_none());
    let after = store.node_by_path(&new, NodeKind::File).unwrap().unwrap();
    assert_eq!(after.id, before.id);
    assert_ne!(after.content_hash, before.content_hash);
    let mut syms_after: Vec<_> = store
        .symbols_of(after.id)
        .unwrap()
        .into_iter()
        .map(|s| (s.name, s.id))
        .collect();
    syms_after.sort();
    assert_eq!(syms_after, syms_before);
    assert_eq!(store.alias(&old).unwrap(), Some(before.id));
}

#[test]
fn events_arrive_in_order() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let mut store = Store::in_memory().unwrap();
    let ev = run(&root, &mut store, 2, 2);
    assert_eq!(ev.first(), Some(&IndexEvent::StageStarted(Stage::Walk)));
    let pos = |f: &dyn Fn(&IndexEvent) -> bool| ev.iter().position(f);
    let files_ready = pos(&|e| matches!(e, IndexEvent::FilesReady { .. })).expect("FilesReady");
    let first_symbols =
        pos(&|e| matches!(e, IndexEvent::SymbolsReady { .. })).expect("SymbolsReady");
    assert!(files_ready < first_symbols);
    let batches = ev
        .iter()
        .filter(|e| matches!(e, IndexEvent::SymbolsReady { .. }))
        .count();
    assert!(batches > 1, "batch size 2 gives several batches");
    assert_eq!(
        ev.iter()
            .filter(|e| matches!(e, IndexEvent::OrderReady { complete: true }))
            .count(),
        1
    );
    let terminal = ev
        .iter()
        .filter(|e| matches!(e, IndexEvent::Finished(_) | IndexEvent::Failed(_)))
        .count();
    assert_eq!(terminal, 1);
    assert!(matches!(ev.last(), Some(IndexEvent::Finished(_))));
    let mut last = 0;
    for e in &ev {
        if let IndexEvent::SymbolsReady { files, .. } = e {
            assert!(*files > last);
            last = *files;
        }
    }
}

#[test]
fn without_git_order_is_incomplete_and_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), false);
    let mut store = Store::in_memory().unwrap();
    let ev = run(&root, &mut store, 2, 100);
    assert!(ev.contains(&IndexEvent::OrderReady { complete: false }));
    assert!(
        store
            .metrics(MetricKey::FirstCommitTime)
            .unwrap()
            .is_empty()
    );
    assert!(store.counts().unwrap().symbols > 0);
}

#[test]
fn cancel_stops_within_one_batch_and_store_opens() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let db = tmp.path().join("index.db");
    let mut store = Store::create(&db).unwrap();
    let cancel = AtomicBool::new(false);
    let seen = RefCell::new(Vec::new());
    let opts = IndexOptions {
        threads: 2,
        batch_files: 1,
        ..IndexOptions::new(&root)
    };
    let r = index_cold(
        &opts,
        &mut store,
        &|e| {
            if matches!(e, IndexEvent::SymbolsReady { .. }) {
                cancel.store(true, Ordering::Relaxed);
            }
            seen.borrow_mut().push(e);
        },
        &cancel,
    );
    let err = r.expect_err("cancelled");
    assert!(is_cancelled(&err), "{err}");
    let ev = seen.into_inner();
    assert_eq!(
        ev.iter()
            .filter(|e| matches!(e, IndexEvent::SymbolsReady { .. }))
            .count(),
        1
    );
    assert!(matches!(ev.last(), Some(IndexEvent::Failed(_))));
    assert!(!ev.iter().any(|e| matches!(e, IndexEvent::Finished(_))));
    drop(store);
    let reopened = Store::open(&db).unwrap();
    let ok: String = reopened
        .raw_connection()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ok, "ok");
    assert!(reopened.counts().unwrap().files > 0);
}

#[test]
fn cancel_before_start_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), false);
    let mut store = Store::in_memory().unwrap();
    let err = index_cold(
        &IndexOptions::new(&root),
        &mut store,
        &|_| {},
        &AtomicBool::new(true),
    )
    .expect_err("cancelled");
    assert!(is_cancelled(&err));
    assert_eq!(store.counts().unwrap().nodes, 0);
}

#[test]
fn missing_root_fails_with_one_failed_event() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::in_memory().unwrap();
    let seen = RefCell::new(Vec::new());
    let r = index_cold(
        &IndexOptions::new(tmp.path().join("nope")),
        &mut store,
        &|e| seen.borrow_mut().push(e),
        &AtomicBool::new(false),
    );
    assert!(r.is_err());
    assert!(matches!(
        seen.into_inner().as_slice(),
        [IndexEvent::Failed(_)]
    ));
}

/// The driver never starts a process (SDD 20): nothing in its source can,
/// in any folder under `src`.
#[test]
fn source_spawns_no_process() {
    let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut files = 0;
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            files += 1;
            let text = std::fs::read_to_string(&path).unwrap();
            for needle in ["std::process", "Command::new", "process::Command"] {
                assert!(
                    !text.contains(needle),
                    "{needle} in the driver source {}",
                    path.display()
                );
            }
        }
    }
    assert!(files > 10, "the source was found");
}

/// A rerun cancelled after its first batch leaves the files it did not
/// reach as the last full run stored them.
#[test]
fn cancelled_rerun_keeps_previous_parse_results() {
    need_git!();
    let tmp = tempfile::tempdir().unwrap();
    let root = make_fixture(tmp.path(), true);
    let mut store = Store::in_memory().unwrap();
    run(&root, &mut store, 2, 100);
    let before = dump_string(&store).unwrap();
    let cancel = AtomicBool::new(false);
    let opts = IndexOptions {
        threads: 2,
        batch_files: 1,
        ..IndexOptions::new(&root)
    };
    let r = index_cold(
        &opts,
        &mut store,
        &|e| {
            if matches!(e, IndexEvent::SymbolsReady { .. }) {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        &cancel,
    );
    assert!(is_cancelled(&r.expect_err("cancelled")));
    assert_eq!(before, dump_string(&store).unwrap());
}

/// Followed folder links, file links and loops give one node per path and
/// the run ends (SDD 21).
#[cfg(unix)]
#[test]
fn folder_links_and_loops_give_unique_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(root.join("real/sub")).unwrap();
    std::fs::write(root.join("real/a.rs"), "pub fn a() {}\n").unwrap();
    std::fs::write(root.join("real/sub/b.rs"), "pub fn b() {}\n").unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("alias")).unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("real/loop")).unwrap();
    std::os::unix::fs::symlink(root.join("real/a.rs"), root.join("fl.rs")).unwrap();
    let mut store = Store::in_memory().unwrap();
    run(&root, &mut store, 2, atlas_index::BATCH_FILES);
    let dump = dump_string(&store).unwrap();
    let mut paths: Vec<&str> = dump
        .lines()
        .filter(|l| l.starts_with("node ") && (l.contains(" File/") || l.contains(" Module/")))
        .filter_map(|l| l.split("path=\"").nth(1)?.split('"').next())
        .collect();
    let n = paths.len();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), n, "{dump}");
    assert!(paths.contains(&"alias/sub/b.rs") && paths.contains(&"fl.rs"));
}
