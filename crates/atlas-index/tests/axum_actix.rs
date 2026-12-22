//! Only the source bytes are indexed. Neither fixture is a build target.
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexOptions, IndexSession, SessionOptions, index_cold};
use atlas_walk::ChangeBatch;

fn evidence(store: &Store) -> Vec<String> {
    let mut entries = Vec::new();
    let mut flagged = HashSet::new();
    store
        .for_each_node(&[NodeKind::Entry, NodeKind::Symbol], |n| {
            if n.kind == NodeKind::Entry {
                entries.push(n);
            } else if n.flags.contains(NodeFlags::ENTRY_POINT) {
                flagged.insert(n.id);
            }
        })
        .unwrap();
    entries.sort_by(|a, b| (a.start_line, &a.name).cmp(&(b.start_line, &b.name)));
    let mut edges = Vec::new();
    store
        .for_each_edge(|edge| {
            if edge.kind == EdgeKind::Receives {
                edges.push(edge);
            }
        })
        .unwrap();
    assert_eq!(edges.len(), entries.len());
    assert_eq!(flagged, edges.iter().map(|e| e.src).collect());
    entries
        .into_iter()
        .map(|entry| {
            let edge = edges.iter().find(|e| e.dst == entry.id).unwrap();
            assert_eq!(edge.count, 1);
            let handler = store.node(edge.src).unwrap().unwrap();
            assert_eq!(handler.kind, NodeKind::Symbol);
            assert_eq!(entry.file, handler.file);
            assert_eq!(entry.parent, handler.file);
            format!(
                "{}:{}-{} {} <- {:?} {:?} {}:{} {}",
                entry.path.display(),
                entry.start_line,
                entry.end_line,
                entry.name,
                edge.kind,
                edge.confidence,
                handler.path.display(),
                handler.start_line,
                handler.name,
            )
        })
        .collect()
}

fn compare(root: &Path, session: &IndexSession, expected: &str) {
    session.wait_for_links();
    let actual = session.with_store(evidence).unwrap();
    assert_eq!(actual, expected.lines().collect::<Vec<_>>());
    // A separate index without references must bind the same declarations.
    let mut fresh = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads: 1,
        refs: false,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut fresh, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(evidence(&fresh), actual);
}

fn exercise(source: &str, expected: &str, remove: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    let file = root.join("routes.rs");
    fs::write(&file, source).unwrap();
    let options = SessionOptions {
        watch: false,
        links: true,
        threads: 1,
        cache_root: Some(tmp.path().join("cache")),
        ..SessionOptions::new(&root)
    };
    let mut session = IndexSession::open(&options, Box::new(|_| {})).unwrap();
    compare(&root, &session, expected);
    let edited = source.replace("/api", "/shop").replace(remove, "");
    let after = expected
        .lines()
        .filter(|l| !l.contains("/items/{id}"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("/api", "/shop");
    for (bytes, want) in [
        (edited.as_str(), after.as_str()),
        ("async fn list() {}\nasync fn create() {}\n", ""),
        (source, expected),
    ] {
        fs::write(&file, bytes).unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![RepoPath::try_from("routes.rs").unwrap()],
                ..ChangeBatch::default()
            })
            .unwrap();
        compare(&root, &session, want);
    }
}

#[test]
fn axum_router_chain_and_nested_method_router() {
    exercise(
        include_str!("fixtures/axum/routes.rs"),
        include_str!("fixtures/axum/expected.txt"),
        r#".route("/items/{id}", get(detail))"#,
    );
}

#[test]
fn actix_scoped_resources_and_registered_attributes() {
    exercise(
        include_str!("fixtures/actix/routes.rs"),
        include_str!("fixtures/actix/expected.txt"),
        ".service(detail)",
    );
}
