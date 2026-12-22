//! Golden index snapshots (SDD 23.3): the committed fixture repository
//! indexes to the committed full dump, byte for byte, on every system, and
//! the compare logic reports what changed.
//!
//! `ATLAS_BLESS=1` rewrites `testdata/golden/fixture-repo.*`; explain any
//! difference in the pull request.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_graph::Store;
use atlas_index::{Committed, IndexOptions, compare, index_cold, snapshot};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golden(ext: &str) -> PathBuf {
    repo_root()
        .join("testdata/golden")
        .join(format!("fixture-repo.{ext}"))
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

/// The fixture in `<tmp>/fixture-repo`, outside any git repository.
fn fresh(tmp: &Path, threads: usize) -> atlas_index::Golden {
    let root = tmp.join("fixture-repo");
    if !root.exists() {
        copy_tree(&repo_root().join("testdata/fixture-repo"), &root);
    }
    let mut store = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads,
        text: true,
        ..IndexOptions::new(&root)
    };
    index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).expect("index");
    snapshot(&store, "fixture-repo", None).unwrap()
}

fn read(ext: &str) -> String {
    std::fs::read_to_string(golden(ext))
        .unwrap_or_else(|e| panic!("{}: {e} (ATLAS_BLESS=1 writes it)", golden(ext).display()))
}

#[test]
fn fixture_matches_committed_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let got = fresh(tmp.path(), 2);
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::create_dir_all(golden("x").parent().unwrap()).unwrap();
        std::fs::write(golden("summary.toml"), &got.summary).unwrap();
        std::fs::write(golden("sample.txt"), &got.sample).unwrap();
        std::fs::write(golden("files.txt"), &got.files).unwrap();
        std::fs::write(golden("dump.txt"), &got.dump).unwrap();
    }
    let want = std::fs::read(golden("dump.txt")).expect("committed full dump");
    if got.dump != want {
        let (g, w) = (
            String::from_utf8_lossy(&got.dump),
            String::from_utf8_lossy(&want),
        );
        for (i, (a, b)) in g.lines().zip(w.lines()).enumerate() {
            if a != b {
                panic!("first difference at line {}:\n got: {a}\nwant: {b}", i + 1);
            }
        }
        panic!("dumps differ in length");
    }
    let (summary, sample, files) = (read("summary.toml"), read("sample.txt"), read("files.txt"));
    let d = compare(
        &got,
        &Committed {
            summary: &summary,
            sample: &sample,
            files: &files,
        },
    );
    assert!(
        d.is_empty() && !d.digest_differs,
        "{d:?}\nfresh metadata: {:?}",
        got.files.lines().find(|line| line.ends_with(" #meta"))
    );
    // The counts read flags from the dump text; keep them honest.
    assert!(summary.contains("generated = 1") && summary.contains("units = 4"));
}

#[test]
fn thread_count_and_folder_do_not_change_the_snapshot() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let one = fresh(a.path(), 1);
    let eight = fresh(b.path(), 8);
    assert_eq!(one.digest, eight.digest);
    assert_eq!(one.summary, eight.summary);
    assert_eq!(one.sample, eight.sample);
    assert_eq!(one.files, eight.files);
}

#[test]
fn a_renamed_symbol_is_reported_with_its_file() {
    let tmp = tempfile::tempdir().unwrap();
    let base = fresh(tmp.path(), 2);
    let (summary, sample, files) = (
        base.summary.clone(),
        base.sample.clone(),
        base.files.clone(),
    );
    let changed = tempfile::tempdir().unwrap();
    let root = changed.path().join("fixture-repo");
    copy_tree(&repo_root().join("testdata/fixture-repo"), &root);
    let lib = root.join("core/src/lib.rs");
    let text = std::fs::read_to_string(&lib).unwrap();
    assert!(text.contains("helper"));
    std::fs::write(&lib, text.replacen("helper", "helper_renamed", 1)).unwrap();
    let now = fresh(changed.path(), 2);
    let d = compare(
        &now,
        &Committed {
            summary: &summary,
            sample: &sample,
            files: &files,
        },
    );
    assert!(d.digest_differs);
    assert!(
        d.paths.iter().any(|p| p.contains("core/src/lib.rs")),
        "{:?}",
        d.paths
    );
    assert!(!d.summary.is_empty());
}
