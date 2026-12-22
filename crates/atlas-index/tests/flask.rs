//! Index only the inert source. Flask and a Python runtime are not needed.
use std::fs;

use atlas_core::{EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexSession, SessionOptions};
use atlas_walk::ChangeBatch;

const SOURCE: &str = include_str!("fixtures/flask/service.py");
const EXPECTED: &str = include_str!("fixtures/flask/expected.txt");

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
    store
        .for_each_node(&[NodeKind::File, NodeKind::Symbol], |node| {
            let active = match node.kind {
                NodeKind::File => entries.iter().any(|entry| entry.file == Some(node.id)),
                _ => edges.iter().any(|edge| edge.src == node.id),
            };
            assert_eq!(
                node.flags.contains(NodeFlags::ENTRY_POINT),
                active,
                "{}",
                node.name
            );
        })
        .unwrap();
    entries.sort_by_key(|entry| (entry.start_line, entry.name.clone()));
    let mut lines = Vec::new();
    for entry in entries {
        let edge = edges.iter().find(|edge| edge.dst == entry.id).unwrap();
        let handler = store.node(edge.src).unwrap().unwrap();
        assert_eq!(handler.kind, NodeKind::Symbol);
        assert_eq!(entry.file, handler.file);
        assert_eq!(entry.parent, handler.parent);
        assert!(entry.flags.contains(NodeFlags::ENTRY_POINT));
        lines.push(format!(
            "{}:{}-{} {} <- {:?} {:?} {} {}:{}",
            entry.path.display(),
            entry.start_line,
            entry.end_line,
            entry.name,
            edge.kind,
            edge.confidence,
            edge.count,
            handler.name,
            handler.start_line
        ));
    }
    lines
}

#[test]
fn decorators_follow_only_registered_blueprints_across_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    let file = root.join("service.py");
    fs::write(&file, SOURCE).unwrap();
    let open = |cache: &str| {
        let options = SessionOptions {
            cache_root: Some(temp.path().join(cache)),
            threads: 1,
            watch: false,
            links: true,
            ..SessionOptions::new(&root)
        };
        let session = IndexSession::open(&options, Box::new(|_| {})).unwrap();
        session.wait_for_links();
        session
    };
    let expected = EXPECTED.lines().collect::<Vec<_>>();
    let cold = open("cache");
    assert_eq!(cold.with_store(evidence).unwrap(), expected);
    drop(cold);
    let mut live = open("cache");
    assert_eq!(live.with_store(evidence).unwrap(), expected);

    let mut edit = |source: &str| {
        fs::write(&file, source).unwrap();
        live.apply_batch(ChangeBatch {
            changed: vec![RepoPath::from_bytes(b"service.py".to_vec()).unwrap()],
            ..ChangeBatch::default()
        })
        .unwrap();
        live.wait_for_links();
        live.with_store(evidence).unwrap()
    };
    let renamed = SOURCE.replace("/v1/", "/v2").replace("update(", "save(");
    let updated = EXPECTED.replace("/v1/", "/v2/").replace("update:", "save:");
    let actual = edit(&renamed);
    assert_eq!(actual, updated.lines().collect::<Vec<_>>());
    assert_eq!(actual, open("fresh").with_store(evidence).unwrap());

    let unmounted = renamed.replace("app.register_blueprint(orders, url_prefix=\"/v2\")", "");
    assert_eq!(edit(&unmounted), [expected[0]]);
    let removed = unmounted.replace("@app.route(\"/health\")", "");
    assert!(edit(&removed).is_empty());
    assert_eq!(edit(SOURCE), expected);
}
