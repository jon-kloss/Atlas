//! Index the Python fixtures as text. No Python runtime or packages required.

use std::collections::HashSet;
use std::fs;
use std::sync::atomic::AtomicBool;

use atlas_core::{EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexOptions, IndexSession, SessionOptions, index_cold};
use atlas_walk::ChangeBatch;

const SERVICE: &str = include_str!("fixtures/fastapi/service.py");
const EXPECTED: &str = include_str!("fixtures/fastapi/expected.txt");

fn evidence(store: &Store) -> Vec<String> {
    let mut entries = Vec::new();
    store
        .for_each_node(&[NodeKind::Entry], |node| entries.push(node))
        .unwrap();
    let mut edges = Vec::new();
    store
        .for_each_edge(|edge| {
            if edge.kind == EdgeKind::Receives {
                edges.push(edge);
            }
        })
        .unwrap();
    assert_eq!(edges.len(), entries.len());
    entries.sort_by_key(|n| (n.path.clone(), n.start_line, n.name.clone()));
    let mut actual = Vec::new();
    let mut handlers = HashSet::new();
    for entry in entries {
        let edge = edges.iter().find(|edge| edge.dst == entry.id).unwrap();
        assert_eq!(edge.count, 1);
        let handler = store.node(edge.src).unwrap().unwrap();
        assert_eq!(handler.kind, NodeKind::Symbol);
        assert_eq!(handler.file, entry.file);
        assert_eq!(handler.parent, entry.parent);
        assert!(entry.flags.contains(NodeFlags::ENTRY_POINT));
        handlers.insert(handler.id);
        actual.push(format!(
            "{}:{}-{} {} <- {:?} {:?} {}:{} {}",
            entry.path.display(),
            entry.start_line,
            entry.end_line,
            entry.name,
            edge.kind,
            edge.confidence,
            handler.path.display(),
            handler.start_line,
            handler.name
        ));
    }
    store
        .for_each_node(&[NodeKind::Symbol], |symbol| {
            assert_eq!(
                symbol.flags.contains(NodeFlags::ENTRY_POINT),
                handlers.contains(&symbol.id),
                "{}",
                symbol.name
            );
        })
        .unwrap();
    actual
}

fn check(session: &IndexSession, expected: &str) {
    session.wait_for_links();
    let rows = session.with_store(evidence).unwrap();
    assert_eq!(rows, expected.lines().collect::<Vec<_>>());
}

#[test]
fn fastapi_routes_follow_includes_and_decorators_on_open_and_edit() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("service");
    fs::create_dir(&root).unwrap();
    for file in ["service.py", "aliases.py", "near_misses.py", "foreign.py"] {
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fastapi");
        fs::copy(std::path::Path::new(fixture).join(file), root.join(file)).unwrap();
    }
    let options = SessionOptions {
        watch: false,
        threads: 1,
        links: true,
        cache_root: Some(temp.path().join("cache")),
        ..SessionOptions::new(&root)
    };
    let open = || IndexSession::open(&options, Box::new(|_| {})).unwrap();
    let first = open();
    check(&first, EXPECTED);
    first.shutdown();
    let mut live = open();
    check(&live, EXPECTED);

    let renamed = SERVICE.replace("/v1", "/v2");
    let without_staff = renamed.replace("prefix=\"/v2\"", "prefix=make_prefix()");
    let removed = without_staff.replace("@app.post(\"/refresh\")", "");
    let v2 = EXPECTED.replace("/v1", "/v2");
    let rest = EXPECTED
        .lines()
        .filter(|line| !line.ends_with(" staff_item"))
        .collect::<Vec<_>>()
        .join("\n");
    let no_post = rest
        .lines()
        .filter(|line| !line.ends_with(" refresh"))
        .collect::<Vec<_>>()
        .join("\n");
    for (source, expected) in [
        (renamed, v2),
        (without_staff, rest),
        (removed, no_post),
        (SERVICE.to_owned(), EXPECTED.to_owned()),
    ] {
        fs::write(root.join("service.py"), source).unwrap();
        live.apply_batch(ChangeBatch {
            changed: vec![RepoPath::from_bytes(b"service.py".to_vec()).unwrap()],
            ..ChangeBatch::default()
        })
        .unwrap();
        check(&live, &expected);
        let fresh_options = IndexOptions {
            threads: 1,
            refs: false,
            ..IndexOptions::new(&root)
        };
        let mut fresh = Store::in_memory().unwrap();
        let stop = AtomicBool::new(false);
        index_cold(&fresh_options, &mut fresh, &|_| {}, &stop).unwrap();
        assert_eq!(evidence(&fresh), live.with_store(evidence).unwrap());
    }
    fs::remove_file(root.join("service.py")).unwrap();
    live.apply_batch(ChangeBatch {
        removed: vec![RepoPath::from_bytes(b"service.py".to_vec()).unwrap()],
        ..ChangeBatch::default()
    })
    .unwrap();
    let aliases = EXPECTED
        .lines()
        .filter(|line| line.starts_with("aliases.py:"))
        .collect::<Vec<_>>()
        .join("\n");
    check(&live, &aliases);
    live.shutdown();
}
