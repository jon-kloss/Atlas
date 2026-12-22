use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{EdgeKind, EntryKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexOptions, IndexSession, SessionOptions, index_cold};
use atlas_walk::ChangeBatch;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../atlas-adapt/tests/fixtures/nextjs"
);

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
        let kind = n.subkind.entry_kind(n.kind).unwrap();
        rows.push(format!(
            "{}:{}-{} {}@{} -> {:?} {:?} {} ({kind:?})",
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

    // A page can conflict with a route in the same directory or
    // claim another router's URL through an optional catch-all.
    for (sibling, suppressed) in [
        ("app/api/orders/[id]/page.tsx", "app/api/"),
        ("app/help/[[...all]]/page.tsx", "pages/help/"),
    ] {
        let conflict = RepoPath::from_bytes(sibling.as_bytes()).unwrap();
        fs::create_dir_all(root.join(sibling).parent().unwrap()).unwrap();
        fs::write(root.join(sibling), "export default function Clash() {}").unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![conflict.clone()],
                ..ChangeBatch::default()
            })
            .unwrap();
        let remaining = EXPECTED
            .lines()
            .filter(|line| !line.starts_with(suppressed))
            .collect::<Vec<_>>()
            .join("\n");
        compare(&session, &root, &remaining);
        fs::remove_file(root.join(sibling)).unwrap();
        session
            .apply_batch(ChangeBatch {
                removed: vec![conflict],
                ..ChangeBatch::default()
            })
            .unwrap();
        compare(&session, &root, EXPECTED);
    }

    let manifest = fs::read_to_string(root.join("package.json")).unwrap();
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
        (
            "package.json",
            manifest.replace("\"next\"", "\"other\""),
            String::new(),
        ),
        ("package.json", manifest, EXPECTED.to_owned()),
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
    session.shutdown();
    fs::write(root.join("package.json"), "{}").unwrap();
    let session = open();
    compare(&session, &root, "");
}

#[test]
fn nested_package_has_its_own_routes_and_other_registrations_keep_their_kind() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let app = root.join("web/src/app");
    fs::create_dir_all(&app).unwrap();
    fs::write(
        root.join("web/package.json"),
        r#"{"dependencies":{"next":"16"}}"#,
    )
    .unwrap();
    fs::write(app.join("page.tsx"), "export default function Home() {}").unwrap();
    fs::write(
        root.join("server.ts"),
        "import express from 'express';\nconst app = express();\nfunction ping() {}\napp.get('/ping', ping);",
    )
    .unwrap();
    let mut store = Store::in_memory().unwrap();
    index_cold(
        &IndexOptions::new(root),
        &mut store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    let mut kinds = Vec::new();
    store
        .for_each_node(&[NodeKind::Entry], |n| {
            kinds.push((n.name, n.subkind.entry_kind(n.kind).unwrap()));
        })
        .unwrap();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            ("GET /".to_owned(), EntryKind::HttpRouteInferredMethod),
            ("GET /ping".to_owned(), EntryKind::HttpRoute),
        ]
    );
}
