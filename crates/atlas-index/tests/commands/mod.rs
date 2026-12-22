//! Index only source text. No invocation of the project or its dependencies.

use std::fs;

use atlas_core::{EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexSession, SessionOptions};
use atlas_walk::ChangeBatch;

fn check(store: &Store, expected: &str) {
    let mut entries = Vec::new();
    store
        .for_each_node(&[NodeKind::Entry], |n| entries.push(n))
        .unwrap();
    entries.sort_by_key(|n| n.start_line);
    let mut edges = Vec::new();
    store
        .for_each_edge(|edge| {
            if edge.kind == EdgeKind::Receives {
                edges.push(edge);
            }
        })
        .unwrap();
    assert_eq!(edges.len(), entries.len());
    let mut evidence = Vec::new();
    for entry in entries {
        let edge = edges.iter().find(|e| e.dst == entry.id).unwrap();
        assert_eq!(edge.count, 1);
        let callback = store.node(edge.src).unwrap().unwrap();
        assert_eq!(callback.kind, NodeKind::Symbol);
        assert_eq!(entry.file, callback.file);
        assert!(callback.flags.contains(NodeFlags::ENTRY_POINT));
        evidence.push(format!(
            "{}:{}-{} {} <- {:?} {:?} {}:{} {}",
            entry.path.display(),
            entry.start_line,
            entry.end_line,
            entry.name,
            edge.kind,
            edge.confidence,
            callback.path.display(),
            callback.start_line,
            callback.name
        ));
    }
    assert_eq!(evidence, expected.lines().collect::<Vec<_>>());
}

fn open(repo: &tempfile::TempDir, path: &str, source: &str) -> IndexSession {
    let root = repo.path().join("repo");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join(path), source).unwrap();
    let opts = SessionOptions {
        threads: 1,
        cache_root: Some(repo.path().join("cache")),
        watch: false,
        links: true,
        ..SessionOptions::new(root)
    };
    let session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    session.wait_for_links();
    session
}

pub fn inspect(path: &str, source: &str, expected: &str) {
    let repo = tempfile::tempdir().unwrap();
    let session = open(&repo, path, source);
    session.with_store(|store| check(store, expected)).unwrap();
}

pub fn exercise(path: &str, source: &str, expected: &str, removed: &str) {
    let repo = tempfile::tempdir().unwrap();
    let mut session = open(&repo, path, source);
    session.with_store(|store| check(store, expected)).unwrap();

    let renamed = source.replace("\"add\"", "\"insert\"");
    let after = expected.replace(" user add ", " user insert ");
    let edit = (renamed.as_str(), after.as_str());
    for (body, want) in [edit, edit, (removed, "")] {
        fs::write(repo.path().join("repo").join(path), body).unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![RepoPath::from_bytes(path.as_bytes().to_vec()).unwrap()],
                ..ChangeBatch::default()
            })
            .unwrap();
        session.wait_for_links();
        session.with_store(|store| check(store, want)).unwrap();
    }
    inspect(path, &renamed, &after);
}
