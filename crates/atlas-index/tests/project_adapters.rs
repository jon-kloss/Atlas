//! Exercise the published example as inert text, including its near misses.
//! Only adapter inputs change after the first index.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{Confidence, EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexOptions, IndexSession, SessionOptions, dump_string, index_cold};
use atlas_walk::ChangeBatch;

fn example(language: &str) -> &'static str {
    let doc = include_str!("../../../docs/project-adapters.md");
    let fence = format!("```{language}\n");
    doc.split_once(fence.as_str())
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0
}

fn verify(root: &Path, session: &IndexSession, active: bool) {
    let mut cold = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads: 1,
        text: false,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut cold, &|_| {}, &AtomicBool::new(false)).unwrap();
    let graph = session.snapshot();
    let count = usize::from(active);
    assert_eq!(
        graph
            .nodes()
            .filter(|&i| graph.kind(i) == NodeKind::Entry)
            .count(),
        count
    );
    session
        .with_store(|store| {
            assert_eq!(dump_string(store).unwrap(), dump_string(&cold).unwrap());
            let path = RepoPath::try_from("cards.ts").unwrap();
            let file = store.node_by_path(&path, NodeKind::File).unwrap().unwrap();
            let symbols = store.symbols_of(file.id).unwrap();
            let handler = symbols.iter().find(|s| s.name == "listCards").unwrap();
            assert_eq!(handler.start_line, 2);
            for node in [&file, handler] {
                assert_eq!(node.flags.contains(NodeFlags::ENTRY_POINT), active);
            }
            let mut entries = Vec::new();
            store
                .for_each_node(&[NodeKind::Entry], |n| entries.push(n))
                .unwrap();
            let mut edges = Vec::new();
            store.for_each_edge(|e| edges.push(e)).unwrap();
            assert_eq!(entries.len(), count);
            assert_eq!(edges.len(), count);
            if active {
                let n = &entries[0];
                assert_eq!(n.name, "GET /cards");
                assert_eq!((n.start_line, n.end_line), (3, 3));
                assert_eq!(n.file, Some(file.id));
                let e = &edges[0];
                assert_eq!((e.src, e.dst), (handler.id, n.id));
                assert_eq!(
                    (e.kind, e.confidence, e.count),
                    (EdgeKind::Receives, Confidence::Likely, 1)
                );
            }
        })
        .unwrap();
}

fn rescan(session: &mut IndexSession) {
    session
        .apply_batch(ChangeBatch {
            rescan: vec![RepoPath::root()],
            ..ChangeBatch::default()
        })
        .unwrap();
}

#[test]
fn project_rules_track_warm_and_live_changes_without_source_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let rules = root.join(".atlas/adapters");
    fs::create_dir_all(&rules).unwrap();
    let manifest = rules.join("board.toml");
    let query = rules.join("board.scm");
    let config = root.join(".atlas/atlas.toml");
    fs::write(&manifest, example("toml")).unwrap();
    fs::write(&query, example("scheme")).unwrap();
    fs::write(root.join("cards.ts"), example("typescript")).unwrap();
    let opts = SessionOptions {
        cache_root: Some(tmp.path().join("cache")),
        threads: 2,
        watch: false,
        ..SessionOptions::new(&root)
    };
    let open = || IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    let session = open();
    verify(&root, &session, true);
    session.shutdown();

    // Simulate a current schema from before the fingerprint was stored.
    let cache = opts.cache_root.as_deref().unwrap();
    let dir = atlas_graph::location::repo_dir_for(cache, &root).unwrap();
    {
        let store = Store::open(&atlas_graph::location::index_path(&dir)).unwrap();
        let before = dump_string(&store).unwrap();
        assert_eq!(
            store
                .raw_connection()
                .execute("DELETE FROM meta WHERE key = 'adapter_fingerprint'", [],)
                .unwrap(),
            1
        );
        assert_eq!(dump_string(&store).unwrap(), before);
    }
    let disabled = "[adapters]\ndisabled = ['board']";
    fs::write(&config, disabled).unwrap();
    let mut session = open();
    verify(&root, &session, false);
    rescan(&mut session);
    assert_eq!(session.last_stats().files_parsed, 0);
    for (policy, active) in [("", true), (disabled, false), ("", true)] {
        fs::write(&config, policy).unwrap();
        rescan(&mut session);
        verify(&root, &session, active);
    }
    let different = example("scheme").replace("\"get\"", "\"put\"");
    for (source, active) in [
        (different.as_str(), false),
        (example("scheme"), true),
        ("(invalid", false),
        (example("scheme"), true),
    ] {
        fs::write(&query, source).unwrap();
        rescan(&mut session);
        verify(&root, &session, active);
    }
    fs::remove_file(manifest).unwrap();
    rescan(&mut session);
    verify(&root, &session, false);
    session.shutdown();
    fs::write(rules.join("renamed.toml"), example("toml")).unwrap();
    let session = open();
    verify(&root, &session, true);
    session.shutdown();
    fs::remove_file(query).unwrap();
    verify(&root, &open(), false);
}
