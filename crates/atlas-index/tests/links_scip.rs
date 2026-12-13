//! SCIP import (story #309): Exact edges from the committed fixture
//! indexes of #307, the merge with the resolver's edges, stale documents,
//! files outside the index, another repository's index, and removal.
//!
//! `ATLAS_BLESS=1` rewrites `tests/expected/scip-<name>.dump.txt`; explain
//! any difference in the pull request. Only index files are read: no
//! indexer runs.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_core::{Confidence, EdgeKind};
use atlas_graph::Store;
use atlas_index::{IndexOptions, LinkOptions, LinkSummary, dump_string, index_cold, index_links};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../atlas-resolve/tests/fixtures/scip")
        .join(name)
}

fn expected(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/expected")
        .join(format!("scip-{name}.dump.txt"))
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

fn links(
    store: &mut Store,
    threads: usize,
    scip: Option<&Path>,
) -> atlas_core::Result<LinkSummary> {
    let opts = LinkOptions {
        threads,
        scip: scip.map(Path::to_path_buf),
        ..LinkOptions::new()
    };
    index_links(&opts, store, &|_| {}, &AtomicBool::new(false))
}

/// A cold index of a copy of fixture `name` in `dir`.
fn indexed(dir: &Path, name: &str, threads: usize) -> (PathBuf, Store) {
    let root = dir.join(name);
    copy_tree(&fixture(name), &root);
    let mut store = Store::create(&dir.join(format!("{name}.sqlite"))).unwrap();
    cold(&root, &mut store, threads);
    (root, store)
}

fn edges(store: &Store) -> Vec<(String, String, EdgeKind, Confidence)> {
    let mut names = std::collections::HashMap::new();
    store
        .for_each_node(
            &[atlas_core::NodeKind::File, atlas_core::NodeKind::Symbol],
            |n| {
                names.insert(
                    n.id,
                    String::from_utf8_lossy(n.path.as_bytes()).into_owned() + "#" + &n.name,
                );
            },
        )
        .unwrap();
    let mut out = Vec::new();
    store
        .for_each_edge(|e| {
            out.push((
                names[&e.src].clone(),
                names[&e.dst].clone(),
                e.kind,
                e.confidence,
            ))
        })
        .unwrap();
    out
}

fn golden(name: &str, got: &str) {
    let path = expected(name);
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(&path, got).unwrap();
    }
    let want = std::fs::read_to_string(&path).expect("expected dump (ATLAS_BLESS=1 writes it)");
    if got != want {
        for (i, (a, b)) in got.lines().zip(want.lines()).enumerate() {
            if a != b {
                panic!(
                    "{name}: first difference at line {}:\n got: {a}\nwant: {b}",
                    i + 1
                );
            }
        }
        panic!("{name}: dumps differ in length");
    }
}

#[test]
fn fixtures_import_to_the_expected_dump_whatever_the_threads() {
    for name in ["rust", "python", "typescript"] {
        let mut dumps = Vec::new();
        for threads in [1, 4] {
            let dir = tempfile::tempdir().unwrap();
            let (_, mut store) = indexed(dir.path(), name, threads);
            let s = links(&mut store, threads, Some(&fixture(name).join("index.scip"))).unwrap();
            let c = s.scip.expect("scip summary");
            assert!(c.used >= 2, "{name}: {c:?}");
            assert!(c.exact_edges > 0, "{name}: {c:?}");
            assert_eq!(c.stale, 0, "{name}: {c:?}");
            assert_eq!(c.blake3.len(), 64);
            dumps.push(dump_string(&store).unwrap());
        }
        assert_eq!(dumps[0], dumps[1], "{name}: threads change the dump");
        assert!(dumps[0].contains(" Exact "), "{name}");
        golden(name, &dumps[0]);
    }
}

#[test]
fn a_covered_file_keeps_no_lower_confidence_import_call_or_type_edge() {
    for name in ["rust", "python", "typescript"] {
        let dir = tempfile::tempdir().unwrap();
        let (_, mut store) = indexed(dir.path(), name, 2);
        links(&mut store, 2, None).unwrap();
        let before = edges(&store);
        assert!(!before.iter().any(|e| e.3 == Confidence::Exact));
        let s = links(&mut store, 2, Some(&fixture(name).join("index.scip"))).unwrap();
        assert!(s.scip.unwrap().used > 0);
        for (src, dst, kind, conf) in edges(&store) {
            if matches!(
                kind,
                EdgeKind::Imports | EdgeKind::Calls | EdgeKind::UsesType
            ) {
                assert_eq!(conf, Confidence::Exact, "{name}: {src} -> {dst} {kind:?}");
            }
        }
    }
}

#[test]
fn a_file_outside_the_index_keeps_its_resolver_edges() {
    let dir = tempfile::tempdir().unwrap();
    let (root, mut store) = {
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        std::fs::write(
            root.join("src/extra.rs"),
            "use crate::shape::Shape;\n\npub fn extra(s: &dyn Shape) -> f64 {\n    s.area()\n}\n",
        )
        .unwrap();
        let mut store = Store::create(&dir.path().join("x.sqlite")).unwrap();
        cold(&root, &mut store, 2);
        (root, store)
    };
    let _ = root;
    links(&mut store, 2, None).unwrap();
    let plain: Vec<_> = edges(&store)
        .into_iter()
        .filter(|e| e.0.starts_with("src/extra.rs"))
        .collect();
    assert!(!plain.is_empty(), "the resolver links the extra file");
    let s = links(&mut store, 2, Some(&fixture("rust").join("index.scip"))).unwrap();
    let c = s.scip.unwrap();
    assert!(c.unmatched == 0 && c.used >= 2, "{c:?}");
    let now: Vec<_> = edges(&store)
        .into_iter()
        .filter(|e| e.0.starts_with("src/extra.rs"))
        .collect();
    assert_eq!(plain, now);
    assert!(now.iter().all(|e| e.3 != Confidence::Exact));
}

#[test]
fn a_stale_document_is_skipped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("rust");
    copy_tree(&fixture("rust"), &root);
    // Lines move down: every definition of shape.rs is now on another line.
    let p = root.join("src/shape.rs");
    let text = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("// one\n// two\n// three\n// four\n{text}")).unwrap();
    let mut store = Store::create(&dir.path().join("x.sqlite")).unwrap();
    cold(&root, &mut store, 2);
    let s = links(&mut store, 2, Some(&fixture("rust").join("index.scip"))).unwrap();
    let c = s.scip.unwrap();
    assert_eq!(c.stale, 1, "{c:?}");
    assert!(c.used >= 1, "{c:?}");
    // The stale file keeps the resolver's edges.
    assert!(
        edges(&store)
            .iter()
            .any(|e| e.0.starts_with("src/shape.rs") && e.3 != Confidence::Exact),
        "{:?}",
        edges(&store)
    );
}

#[test]
fn an_index_that_mostly_does_not_match_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = indexed(dir.path(), "rust", 2);
    // Another repository's index: its documents match no file.
    let err = links(&mut store, 2, Some(&fixture("python").join("index.scip"))).unwrap_err();
    assert!(err.to_string().contains("refused"), "{err}");
    let err = links(&mut store, 2, Some(&dir.path().join("missing.scip"))).unwrap_err();
    assert!(err.to_string().contains("SCIP"), "{err}");

    // Every file edited since the index: refused as stale.
    let root = dir.path().join("rust");
    for f in ["lib.rs", "shape.rs", "util.rs"] {
        let p = root.join("src").join(f);
        let t = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, format!("// a\n// b\n// c\n// d\n{t}")).unwrap();
    }
    let mut store = Store::create(&dir.path().join("y.sqlite")).unwrap();
    cold(&root, &mut store, 2);
    let err = links(&mut store, 2, Some(&fixture("rust").join("index.scip"))).unwrap_err();
    assert!(err.to_string().contains("refused"), "{err}");
}

#[test]
fn running_again_without_scip_removes_every_exact_edge() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut store) = indexed(dir.path(), "rust", 2);
    links(&mut store, 2, None).unwrap();
    let plain = dump_string(&store).unwrap();
    links(&mut store, 2, Some(&fixture("rust").join("index.scip"))).unwrap();
    assert!(edges(&store).iter().any(|e| e.3 == Confidence::Exact));
    assert!(
        store
            .meta("scip_blake3")
            .unwrap()
            .is_some_and(|v| v.len() == 64)
    );
    links(&mut store, 2, None).unwrap();
    assert!(!edges(&store).iter().any(|e| e.3 == Confidence::Exact));
    assert_eq!(store.meta("scip_blake3").unwrap(), None);
    assert_eq!(dump_string(&store).unwrap(), plain);
}

/// An open session with links on a store whose links came with a SCIP
/// index (story #306): opening keeps every Exact edge; a save of one file
/// turns that file's Exact edges into resolver edges, and the other
/// files keep theirs.
#[test]
fn a_session_keeps_exact_edges_until_their_file_is_re_resolved() {
    use atlas_index::{IndexSession, SessionOptions};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("rust");
    copy_tree(&fixture("rust"), &root);
    let cache = dir.path().join("cache");
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(cache.clone()),
        watch: false,
        links: true,
        ..SessionOptions::new(&root)
    };
    // The index the session will open, with SCIP links.
    let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_links();
    s.shutdown();
    let repo_dir =
        atlas_graph::location::repo_dir_for(&cache, &root.canonicalize().unwrap()).unwrap();
    {
        let mut store = Store::open(&repo_dir.join("index.sqlite")).unwrap();
        links(&mut store, 2, Some(&fixture("rust").join("index.scip"))).unwrap();
    }
    let exact_by_file = |s: &IndexSession| -> std::collections::BTreeMap<String, usize> {
        s.with_store(|st| {
            let mut m = std::collections::BTreeMap::new();
            for (src, _, _, c) in edges(st) {
                if c == Confidence::Exact {
                    *m.entry(src.split('#').next().unwrap().to_owned())
                        .or_default() += 1;
                }
            }
            m
        })
        .unwrap()
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_links();
    let before = exact_by_file(&s);
    assert!(before.len() >= 2, "{before:?}");
    // Edit one file with Exact edges, body only.
    let (edited, _) = before.iter().next().unwrap();
    let edited = edited.clone();
    let text = std::fs::read_to_string(root.join(&edited)).unwrap();
    std::fs::write(root.join(&edited), format!("{text}\n// edited\n")).unwrap();
    let path = atlas_core::RepoPath::from_bytes(edited.as_bytes().to_vec()).unwrap();
    s.apply_batch(atlas_walk::ChangeBatch {
        changed: vec![path],
        ..Default::default()
    })
    .unwrap();
    s.wait_for_links();
    let after = exact_by_file(&s);
    assert!(!after.contains_key(&edited), "{after:?}");
    let mut rest = before.clone();
    rest.remove(&edited);
    assert_eq!(after, rest);
}
