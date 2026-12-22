//! Index only the bytes of the fixture. Never load the framework.
use std::fs;
use std::path::Path;

use atlas_core::{EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexSession, SessionOptions};
use atlas_walk::ChangeBatch;

const SERVER: &str = include_str!("fixtures/fastify/server.ts");
const MISSES: &str = include_str!("fixtures/fastify/misses.ts");
const EXPECTED: &str = include_str!("fixtures/fastify/expected.txt");

fn open(root: &Path, cache: &Path) -> IndexSession {
    let mut options = SessionOptions::new(root);
    options.watch = false;
    options.threads = 2;
    options.links = true;
    options.cache_root = Some(cache.to_owned());
    let index = IndexSession::open(&options, Box::new(|_| {})).unwrap();
    index.wait_for_links();
    index
}

fn evidence(store: &Store) -> String {
    let mut entries = Vec::new();
    store
        .for_each_node(&[NodeKind::Entry], |n| entries.push(n))
        .unwrap();
    entries.sort_by_key(|n| (n.path.clone(), n.start_line));
    let mut edges = Vec::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::Receives {
                edges.push(e);
            }
        })
        .unwrap();
    let mut rows = Vec::new();
    for entry in entries {
        let pos = edges
            .iter()
            .position(|e| e.dst == entry.id)
            .expect("unbound entry");
        let edge = edges.swap_remove(pos);
        let handler = store.node(edge.src).unwrap().unwrap();
        let file = store.node(entry.file.unwrap()).unwrap().unwrap();
        assert_eq!(handler.kind, NodeKind::Symbol);
        assert_eq!(file.kind, NodeKind::File);
        assert_eq!(entry.path, file.path);
        assert_eq!(handler.file, Some(file.id));
        for n in [&entry, &handler, &file] {
            assert!(n.flags.contains(NodeFlags::ENTRY_POINT));
        }
        rows.push(format!(
            "{}:{} {} --{:?} {:?} x{}--> {}:{}-{} {}",
            file.path.display(),
            handler.start_line,
            handler.name,
            edge.kind,
            edge.confidence,
            edge.count,
            entry.path.display(),
            entry.start_line,
            entry.end_line,
            entry.name
        ));
    }
    assert!(edges.is_empty(), "extra receives edges: {edges:?}");
    rows.join("\n")
}

fn save(root: &Path, index: &mut IndexSession, source: &str) {
    fs::write(root.join("server.ts"), source).unwrap();
    index
        .apply_batch(ChangeBatch {
            changed: vec![RepoPath::from_bytes(b"server.ts".to_vec()).unwrap()],
            ..ChangeBatch::default()
        })
        .unwrap();
    index.wait_for_links();
}

#[test]
fn exact_fastify_entries_and_edges_after_prefix_edit_and_removal() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    let cache = temp.path().join("cache");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("server.ts"), SERVER).unwrap();
    fs::write(root.join("misses.ts"), MISSES).unwrap();
    let expected = EXPECTED.trim_end();
    let cold = open(&root, &cache);
    assert_eq!(cold.with_store(evidence).unwrap(), expected);
    drop(cold);
    let mut live = open(&root, &cache);
    assert_eq!(live.with_store(evidence).unwrap(), expected);

    let edit = SERVER.replace("/shop", "/store");
    save(&root, &mut live, &edit);
    assert_eq!(
        live.with_store(evidence).unwrap(),
        expected.replace("/shop", "/store")
    );

    // Dynamic prefixes cannot fall back to the child's unprefixed path.
    save(&root, &mut live, &edit.replace("'/store'", "fromEnv()"));
    let roots = expected.lines().take(3).collect::<Vec<_>>().join("\n");
    assert_eq!(live.with_store(evidence).unwrap(), roots);

    save(&root, &mut live, SERVER.split("api.get(").next().unwrap());
    let remaining = live.with_store(evidence).unwrap();
    assert_eq!(remaining, expected.lines().next().unwrap());
    drop(live);
    let fresh = open(&root, &temp.path().join("fresh"));
    assert_eq!(fresh.with_store(evidence).unwrap(), remaining);
}
