#[path = "../src/nextjs.rs"]
mod nextjs;

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexOptions, IndexSession, SessionOptions, index_cold};
use atlas_walk::{ChangeBatch, WalkOptions, build_tree, discover_units, units::disk_reader, walk};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../atlas-adapt/tests/fixtures/nextjs"
);

#[test]
fn detection_is_local_to_the_innermost_package() {
    let root = Path::new(FIXTURE);
    let files = walk(&WalkOptions::new(root)).files;
    let read = disk_reader(root);
    let units = discover_units(&files, "fixture", &read);
    let tree = build_tree(&files, &units);
    let detected = nextjs::packages(&tree, &read);
    assert_eq!(detected.len(), 1);
    for (file, unit) in files.iter().zip(&tree.file_unit) {
        assert_eq!(
            detected.contains(&unit.unwrap()),
            !file.rel_path.starts_with("packages"),
            "{:?}",
            file.rel_path
        );
    }
    assert_eq!(tree.units.len(), 2);
    for manifest in [
        r#"{"name":"next","scripts":{"start":"next start"}}"#,
        r#"{"dependencies":{"next-auth":"1.0.0"}}"#,
        r#"{"dependencies":{"next":true}}"#,
        r#"{"dependencies":{"next":" "}}"#,
        r#"{"dependencies":{"next":"16"}"#,
    ] {
        assert!(nextjs::packages(&tree, &|_| Some(manifest.as_bytes().to_vec())).is_empty());
    }
}

fn copy_fixture(dir: &Path, dest: &Path) {
    fs::create_dir_all(dest).unwrap();
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        let target = dest.join(item.file_name());
        if item.file_type().unwrap().is_dir() {
            copy_fixture(&item.path(), &target);
        } else {
            fs::copy(item.path(), target).unwrap();
        }
    }
}

fn entries(store: &Store) -> String {
    let mut nodes = Vec::new();
    store
        .for_each_node(&[NodeKind::Entry], |n| nodes.push(n))
        .unwrap();
    let mut edges = Vec::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::Receives {
                edges.push(e);
            }
        })
        .unwrap();
    assert_eq!(edges.len(), nodes.len());
    let mut rows = Vec::new();
    for n in nodes {
        let edge = edges.iter().find(|e| e.dst == n.id).unwrap();
        let handler = store.node(edge.src).unwrap().unwrap();
        let file = store.node(n.file.unwrap()).unwrap().unwrap();
        assert_eq!(edge.count, 1);
        assert_eq!(handler.kind, NodeKind::Symbol);
        assert_eq!(handler.parent, Some(file.id));
        assert_eq!(n.parent, Some(file.id));
        assert_eq!(n.path, file.path);
        for node in [&handler, &file, &n] {
            assert!(node.flags.contains(NodeFlags::ENTRY_POINT));
        }
        rows.push(format!(
            "{}:{}-{} {}@{} -> {:?} {:?} {}",
            file.path.display(),
            n.start_line,
            n.end_line,
            handler.name,
            handler.start_line,
            edge.kind,
            edge.confidence,
            n.name
        ));
    }
    rows.sort();
    rows.join("\n")
}

fn compare(session: &IndexSession, root: &Path, expected: &str) {
    session.wait_for_links();
    assert_eq!(session.with_store(entries).unwrap(), expected.trim_end());
    let mut fresh = Store::in_memory().unwrap();
    let mut options = IndexOptions::new(root);
    options.refs = true;
    options.threads = 1;
    index_cold(&options, &mut fresh, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(entries(&fresh), expected.trim_end());
}

#[test]
fn stored_routes_follow_export_and_package_edits() {
    const EXPECTED: &str = include_str!("fixtures/nextjs.expected.txt");
    const ROUTE: &str = "app/api/orders/[id]/route.ts";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    copy_fixture(Path::new(FIXTURE), &root);
    let mut options = SessionOptions::new(&root);
    options.cache_root = Some(tmp.path().join("cache"));
    options.watch = false;
    options.links = true;
    options.threads = 2;
    let open = || IndexSession::open(&options, Box::new(|_| {})).unwrap();
    let session = open();
    compare(&session, &root, EXPECTED);
    session.shutdown();
    let mut session = open();
    compare(&session, &root, EXPECTED);

    let source = fs::read_to_string(root.join(ROUTE)).unwrap();
    let renamed = source.replace("PATCH", "PUT");
    let removed = source.replace("export const PATCH", "const PATCH");
    let without_patch = EXPECTED
        .lines()
        .filter(|line| !line.contains("PATCH"))
        .collect::<Vec<_>>()
        .join("\n");
    for (path, contents, expected) in [
        (ROUTE, renamed, EXPECTED.replace("PATCH", "PUT")),
        (ROUTE, removed, without_patch),
        (ROUTE, source, EXPECTED.to_owned()),
        ("package.json", "{}".to_owned(), String::new()),
    ] {
        fs::write(root.join(path), contents).unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![RepoPath::from_bytes(path.as_bytes()).unwrap()],
                ..ChangeBatch::default()
            })
            .unwrap();
        compare(&session, &root, &expected);
    }
}
