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
        store
            .for_each_edge(|e| {
                if e.kind == EdgeKind::Calls {
                    let calls = store.calls_from(e.src, Confidence::Possible, 100).unwrap();
                    assert!(calls.ordered.is_empty());
                    assert!(calls.unordered.iter().any(|site| {
                        site.column.is_none()
                            && site.line.is_some()
                            && site.candidates[0].dst == e.dst
                            && site.candidates[0].confidence == Confidence::Exact
                    }));
                }
            })
            .unwrap();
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

/// Story #457: a session given a SCIP index.
mod session_with_scip {
    use super::*;
    use atlas_index::{IndexSession, ScipReport, SessionOptions};

    fn options(root: &Path, cache: &Path, scip: Option<PathBuf>) -> SessionOptions {
        SessionOptions {
            threads: 2,
            cache_root: Some(cache.to_path_buf()),
            watch: false,
            links: true,
            scip,
            ..SessionOptions::new(root)
        }
    }

    fn open(opts: &SessionOptions) -> IndexSession {
        let s = IndexSession::open(opts, Box::new(|_| {})).unwrap();
        s.wait_for_links();
        s
    }

    fn session_edges(s: &IndexSession) -> Vec<(String, String, EdgeKind, Confidence)> {
        let mut e = s.with_store(edges).unwrap();
        e.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
        e
    }

    fn report(s: &IndexSession) -> ScipReport {
        s.scip_report().expect("a report")
    }

    fn meta(s: &IndexSession) -> Option<String> {
        s.with_store(|st| st.meta("scip_blake3").unwrap()).unwrap()
    }

    /// The edges `atlas index --links --scip` stores for fixture `name`,
    /// and the store's dump without measures (the session does not
    /// measure; the app measures afterwards).
    fn cli_edges(dir: &Path, name: &str) -> (Vec<(String, String, EdgeKind, Confidence)>, String) {
        let (_, mut store) = indexed(&dir.join("cli"), name, 2);
        let opts = LinkOptions {
            threads: 2,
            measure: false,
            scip: Some(fixture(name).join("index.scip")),
            ..LinkOptions::new()
        };
        index_links(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
        let mut e = edges(&store);
        e.sort_by(|a, b| format!("{a:?}").cmp(&format!("{b:?}")));
        (e, dump_string(&store).unwrap())
    }

    #[test]
    fn opening_with_an_index_stores_what_the_resolve_stage_stores() {
        for name in ["rust", "python", "typescript"] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join(name);
            copy_tree(&fixture(name), &root);
            let index = fixture(name).join("index.scip");
            let s = open(&options(&root, &dir.path().join("cache"), Some(index)));
            let got = session_edges(&s);
            assert!(got.iter().any(|e| e.3 == Confidence::Exact), "{name}");
            let (want, want_dump) = cli_edges(dir.path(), name);
            assert_eq!(got, want, "{name}");
            // The whole store, sites and names included.
            let dump = s.with_store(|st| dump_string(st).unwrap()).unwrap();
            assert_eq!(dump, want_dump, "{name}: dumps differ");
            let r = report(&s);
            let sum = r.summary.clone().expect("summary");
            assert!(sum.used >= 2 && sum.stale == 0, "{name}: {r:?}");
            assert!(
                r.done && r.refused.is_none() && r.replaced == 0,
                "{name}: {r:?}"
            );
            assert_eq!(meta(&s), Some(sum.blake3), "{name}");
            s.shutdown();
        }
    }

    #[test]
    fn a_save_replaces_that_files_exact_edges_and_reopening_imports_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        let cache = dir.path().join("cache");
        let opts = options(&root, &cache, Some(fixture("rust").join("index.scip")));
        let exact = |s: &IndexSession| -> std::collections::BTreeMap<String, usize> {
            let mut m = std::collections::BTreeMap::new();
            for (src, _, _, c) in session_edges(s) {
                if c == Confidence::Exact {
                    *m.entry(src.split('#').next().unwrap().to_owned())
                        .or_default() += 1;
                }
            }
            m
        };
        let mut s = open(&opts);
        let before = exact(&s);
        assert!(before.len() >= 2, "{before:?}");
        let edited = before.keys().next().unwrap().clone();
        let text = std::fs::read_to_string(root.join(&edited)).unwrap();
        std::fs::write(root.join(&edited), format!("{text}\n// edited\n")).unwrap();
        let path = atlas_core::RepoPath::from_bytes(edited.as_bytes().to_vec()).unwrap();
        s.apply_batch(atlas_walk::ChangeBatch {
            changed: vec![path],
            ..Default::default()
        })
        .unwrap();
        s.wait_for_links();
        let after = exact(&s);
        assert!(!after.contains_key(&edited), "{after:?}");
        let mut rest = before.clone();
        rest.remove(&edited);
        assert_eq!(after, rest);
        assert_eq!(report(&s).replaced, 1);
        s.shutdown();

        // Opened again: the edit moved no definition, so the document
        // still describes the file and its Exact edges come back.
        let s = open(&opts);
        let r = report(&s);
        assert_eq!(r.summary.as_ref().unwrap().stale, 0, "{r:?}");
        assert_eq!(exact(&s), before);
        s.shutdown();
    }

    #[test]
    fn exact_edges_into_a_symbol_that_is_gone_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        let mut s = open(&options(
            &root,
            &dir.path().join("cache"),
            Some(fixture("rust").join("index.scip")),
        ));
        let into_circle = |s: &IndexSession| {
            session_edges(s)
                .into_iter()
                .filter(|e| e.0.starts_with("src/util.rs") && e.3 == Confidence::Exact)
                .map(|e| e.1)
                .collect::<Vec<_>>()
        };
        assert!(
            into_circle(&s).iter().any(|d| d.ends_with("#Shape")),
            "{:?}",
            into_circle(&s)
        );
        // `Shape` is renamed: util.rs is a referrer and keeps its document,
        // but no edge may point at the symbol that is gone (the edge list
        // looks every end up by id).
        let p = root.join("src/shape.rs");
        let text = std::fs::read_to_string(&p)
            .unwrap()
            .replace("trait Shape", "trait Form")
            .replace("impl Shape", "impl Form");
        std::fs::write(&p, text).unwrap();
        s.apply_batch(atlas_walk::ChangeBatch {
            changed: vec![atlas_core::RepoPath::from_bytes(b"src/shape.rs".to_vec()).unwrap()],
            ..Default::default()
        })
        .unwrap();
        s.wait_for_links();
        let now = into_circle(&s);
        assert!(!now.iter().any(|d| d.contains("#Shape")), "{now:?}");
        assert!(now.iter().any(|d| d.ends_with("#shape.rs")), "{now:?}");
        assert_eq!(report(&s).replaced, 1);
        s.shutdown();
    }

    #[test]
    fn a_refused_index_leaves_the_resolvers_edges_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        let cache = dir.path().join("cache");
        let plain = {
            let s = open(&options(&root, &cache, None));
            let e = session_edges(&s);
            s.shutdown();
            e
        };
        // Import first, then open with another repository's index: the
        // Exact edges of the first go.
        let s = open(&options(
            &root,
            &cache,
            Some(fixture("rust").join("index.scip")),
        ));
        assert!(meta(&s).is_some());
        s.shutdown();
        let s = open(&options(
            &root,
            &cache,
            Some(fixture("python").join("index.scip")),
        ));
        let r = report(&s);
        assert!(r.summary.is_none(), "{r:?}");
        assert!(r.refused.as_deref().unwrap().contains("refused"), "{r:?}");
        assert_eq!(session_edges(&s), plain);
        assert_eq!(meta(&s), None);
        s.shutdown();
        // A file that is not there is refused too.
        let s = open(&options(&root, &cache, Some(dir.path().join("none.scip"))));
        assert!(report(&s).refused.unwrap().contains("SCIP"));
        s.shutdown();
    }

    #[test]
    fn a_full_relink_drops_every_exact_edge_and_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        let mut s = open(&options(
            &root,
            &dir.path().join("cache"),
            Some(fixture("rust").join("index.scip")),
        ));
        assert!(session_edges(&s).iter().any(|e| e.3 == Confidence::Exact));
        // A manifest change relinks every file.
        let toml = root.join("Cargo.toml");
        let text = std::fs::read_to_string(&toml).unwrap();
        std::fs::write(&toml, format!("{text}\n# edited\n")).unwrap();
        s.apply_batch(atlas_walk::ChangeBatch {
            changed: vec![atlas_core::RepoPath::from_bytes(b"Cargo.toml".to_vec()).unwrap()],
            ..Default::default()
        })
        .unwrap();
        s.wait_for_links();
        assert!(!session_edges(&s).iter().any(|e| e.3 == Confidence::Exact));
        assert!(report(&s).dropped);
        assert_eq!(meta(&s), None);
        s.shutdown();
    }

    /// Every update's resolves are compared with a fresh build while a
    /// SCIP plan is held (`link_check`): saves of a covered file, of a file
    /// the index does not cover and of a referrer of a covered file.
    #[test]
    fn link_checked_saves_pass_with_a_plan_held() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        std::fs::write(
            root.join("src/extra.rs"),
            "use crate::shape::Shape;\n\npub fn extra(s: &dyn Shape) -> f64 {\n    s.area()\n}\n",
        )
        .unwrap();
        let lib = root.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(&lib, format!("{text}pub mod extra;\n")).unwrap();
        let mut opts = options(
            &root,
            &dir.path().join("cache"),
            Some(fixture("rust").join("index.scip")),
        );
        opts.link_check = true;
        let mut s = open(&opts);
        assert!(report(&s).summary.unwrap().used >= 2);
        let save = |s: &mut IndexSession, path: &str, text: String| {
            std::fs::write(root.join(path), text).unwrap();
            s.apply_batch(atlas_walk::ChangeBatch {
                changed: vec![atlas_core::RepoPath::from_bytes(path.as_bytes().to_vec()).unwrap()],
                ..Default::default()
            })
            .unwrap();
            s.wait_for_links();
        };
        let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
        // Uncovered file, body only.
        save(&mut s, "src/extra.rs", read("src/extra.rs") + "// x\n");
        // Covered file that util.rs refers to: `Shape` renamed, so util.rs
        // is re-resolved as a referrer with its own document kept.
        save(
            &mut s,
            "src/shape.rs",
            read("src/shape.rs")
                .replace("trait Shape", "trait Form")
                .replace("impl Shape", "impl Form"),
        );
        assert!(
            s.last_link_stats().resolved.len() > 1,
            "a referrer was re-resolved: {:?}",
            s.last_link_stats()
        );
        // Covered referrer itself.
        save(&mut s, "src/util.rs", read("src/util.rs") + "// y\n");
        let r = report(&s);
        assert_eq!(r.replaced, 2, "{r:?}");
        assert!(r.refused.is_none(), "{r:?}");
        let exact: Vec<_> = session_edges(&s)
            .into_iter()
            .filter(|e| e.3 == Confidence::Exact)
            .collect();
        assert!(
            exact.iter().all(|e| e.0.starts_with("src/lib.rs")),
            "only lib.rs keeps its document: {exact:?}"
        );
        s.shutdown();
    }

    #[test]
    fn without_links_or_an_index_there_is_no_report() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("rust");
        copy_tree(&fixture("rust"), &root);
        let cache = dir.path().join("cache");
        let s = open(&options(&root, &cache, None));
        assert_eq!(s.scip_report(), None);
        s.shutdown();
        let mut o = options(&root, &cache, Some(fixture("rust").join("index.scip")));
        o.links = false;
        let s = open(&o);
        assert_eq!(s.scip_report(), None);
        s.shutdown();
    }
}
