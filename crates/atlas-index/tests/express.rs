//! Read the fixture as inert text. Never install dependencies or run it.
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_core::{Confidence, EdgeKind, NodeFlags, NodeKind, RepoPath};
use atlas_graph::{Graph, Load, Store};
use atlas_index::{
    IndexOptions, IndexSession, LinkOptions, SessionOptions, dump_string, index_cold, index_links,
};
use atlas_walk::ChangeBatch;

const ORDERS: &str = include_str!("fixtures/express/orders.ts");
const EXPECTED: &str = include_str!("fixtures/express/expected.txt");

fn path() -> RepoPath {
    RepoPath::from_bytes(b"orders.ts".to_vec()).unwrap()
}

fn cold(root: &Path, store: &mut Store) {
    let stop = AtomicBool::new(false);
    let opts = IndexOptions {
        threads: 1,
        refs: true,
        text: false,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &stop).unwrap();
    let opts = LinkOptions {
        threads: 1,
        measure: false,
        ..LinkOptions::new()
    };
    index_links(&opts, store, &|_| {}, &stop).unwrap();
}

fn check(store: &Store, graph: &Graph, expected: &str) {
    let file = store
        .node_by_path(&path(), NodeKind::File)
        .unwrap()
        .unwrap();
    let symbols = store.symbols_of(file.id).unwrap();
    assert!(symbols.iter().all(|n| n.kind == NodeKind::Symbol));
    let handler = symbols.iter().find(|n| n.name == "createOrder").unwrap();
    let mut entries = Vec::new();
    store
        .for_each_node(&[NodeKind::Entry], |n| entries.push(n))
        .unwrap();
    entries.sort_by_key(|n| n.start_line);
    let active = !entries.is_empty();
    assert_eq!(file.flags.contains(NodeFlags::ENTRY_POINT), active);
    assert_eq!(handler.flags.contains(NodeFlags::ENTRY_POINT), active);
    assert_eq!(
        store
            .unused_symbols()
            .unwrap()
            .iter()
            .any(|(n, _)| *n == handler.id),
        !active
    );
    let ix = graph.ix(file.id).unwrap();
    assert_eq!(graph.flags(ix).contains(NodeFlags::ENTRY_POINT), active);
    assert_eq!(
        graph
            .nodes()
            .filter(|&i| graph.kind(i) == NodeKind::Entry)
            .count(),
        entries.len()
    );
    let mut actual = Vec::new();
    let mut receives = Vec::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::Receives {
                receives.push(e);
            }
        })
        .unwrap();
    assert_eq!(receives.len(), entries.len());
    for n in entries {
        assert_eq!((n.file, n.parent), (Some(file.id), Some(file.id)));
        assert_eq!(n.start_line, n.end_line);
        let e = receives.iter().find(|e| e.dst == n.id).unwrap();
        assert_eq!((e.src, e.count), (handler.id, 1));
        let entry = graph.ix(n.id).unwrap();
        assert!(
            graph
                .out
                .row(ix)
                .any(|i| graph.out.target[i] == entry && graph.out.kind[i] == EdgeKind::Receives)
        );
        actual.push(format!(
            "{}:{} {} <- {:?} {:?} {}:{} {}",
            n.path.display(),
            n.start_line,
            n.name,
            e.kind,
            e.confidence,
            handler.path.display(),
            handler.start_line,
            handler.name
        ));
    }
    let calls = store
        .calls_from(handler.id, Confidence::Likely, 10)
        .unwrap();
    assert!(!calls.truncated && calls.unordered.is_empty());
    for site in calls.ordered {
        let (line, _) = site.position_for(&file.content_hash.unwrap()).unwrap();
        assert_eq!(site.candidates.len(), 1);
        let c = site.candidates[0];
        let dst = store.node(c.dst).unwrap().unwrap();
        actual.push(format!(
            "{}:{} {} -> {:?} {:?} {}:{} {}",
            file.path.display(),
            line,
            handler.name,
            site.kind,
            c.confidence,
            dst.path.display(),
            dst.start_line,
            dst.name
        ));
    }
    assert_eq!(actual, expected.lines().collect::<Vec<_>>());
}

fn compare(root: &Path, session: &IndexSession, expected: &str) {
    session.wait_for_links();
    let mut fresh = Store::in_memory().unwrap();
    cold(root, &mut fresh);
    let graph = session.snapshot();
    session
        .with_store(|store| {
            check(store, &graph, expected);
            assert_eq!(dump_string(store).unwrap(), dump_string(&fresh).unwrap());
        })
        .unwrap();
}

#[test]
fn adding_an_entry_without_a_resolver_updates_the_in_memory_graph() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("orders.ts"), "function save() {}").unwrap();
    let opts = SessionOptions {
        cache_root: Some(tmp.path().join("cache")),
        watch: false,
        threads: 1,
        links: false,
        ..SessionOptions::new(&root)
    };
    let mut session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    fs::write(root.join("orders.ts"), "import make from 'express'; const app = make(); function save() {} app.post('/orders', save);").unwrap();
    session
        .apply_batch(ChangeBatch {
            changed: vec![path()],
            ..ChangeBatch::default()
        })
        .unwrap();
    let graph = session.snapshot();
    let entry = graph
        .nodes()
        .find(|&i| graph.kind(i) == NodeKind::Entry)
        .unwrap();
    let file = graph.file(entry).unwrap();
    assert!(
        graph
            .inc
            .row(entry)
            .any(|i| graph.inc.kind[i] == EdgeKind::Receives && graph.inc.target[i] == file)
    );
}

#[test]
fn same_line_same_path_registrations_keep_their_own_handlers() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let prelude = "import make from 'express'; const app = make(); function a() {} function b() {}";
    let calls = "app.post('/same', a); app.post('/same', b);";
    fs::write(root.join("orders.ts"), format!("{prelude}\n{calls}")).unwrap();
    let mut store = Store::in_memory().unwrap();
    cold(root, &mut store);
    let first = dump_string(&store).unwrap();
    let file = store
        .node_by_path(&path(), NodeKind::File)
        .unwrap()
        .unwrap();
    let handlers = |s: &Store| {
        let mut pairs = s
            .entries_of(file.id)
            .unwrap()
            .into_iter()
            .map(|n| {
                assert_eq!(n.name, "POST /same");
                let edges = s.edges_to(n.id).unwrap();
                assert_eq!(edges.len(), 1);
                (s.node(edges[0].src).unwrap().unwrap().name, n.id)
            })
            .collect::<Vec<_>>();
        pairs.sort();
        pairs
    };
    let old = handlers(&store);
    assert_eq!(
        old.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    cold(root, &mut store);
    assert_eq!(first, dump_string(&store).unwrap());
    fs::write(
        root.join("orders.ts"),
        format!("{prelude}\napp.post('/same', b); app.post('/same', a);"),
    )
    .unwrap();
    cold(root, &mut store);
    assert_eq!(handlers(&store), old);
    let mut fresh = Store::in_memory().unwrap();
    cold(root, &mut fresh);
    assert_eq!(dump_string(&store).unwrap(), dump_string(&fresh).unwrap());
}

#[test]
fn express_entries_follow_registrations_and_preserve_ordered_calls() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("orders");
    fs::create_dir(&root).unwrap();
    for (name, source) in [
        ("orders.ts", ORDERS),
        ("other.ts", include_str!("fixtures/express/other.ts")),
        (
            "validation.ts",
            include_str!("fixtures/express/validation.ts"),
        ),
        ("storage.ts", include_str!("fixtures/express/storage.ts")),
    ] {
        fs::write(root.join(name), source).unwrap();
    }
    let mut db = Store::in_memory().unwrap();
    cold(&root, &mut db);
    let first = dump_string(&db).unwrap();
    cold(&root, &mut db);
    assert_eq!(first, dump_string(&db).unwrap());
    let mut graph = Graph::load(&db, Load::Structure).unwrap();
    graph.load_edges(&db).unwrap();
    check(&db, &graph, EXPECTED);

    let opts = SessionOptions {
        cache_root: Some(tmp.path().join("cache")),
        watch: false,
        threads: 2,
        links: true,
        link_check: true,
        ..SessionOptions::new(&root)
    };
    let session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    compare(&root, &session, EXPECTED);
    session.shutdown();
    let mut session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    compare(&root, &session, EXPECTED);

    let renamed = ORDERS.replace("\"/orders\"", "\"/purchases\"");
    let removed = renamed
        .replace("app.post(\"/purchases\", createOrder);", "")
        .replace("app.post(\"/v1/orders\", createOrder);", "");
    for (source, expected) in [
        (renamed, EXPECTED.replace("POST /orders", "POST /purchases")),
        (
            removed,
            EXPECTED.lines().skip(2).collect::<Vec<_>>().join("\n"),
        ),
        (ORDERS.to_owned(), EXPECTED.to_owned()),
    ] {
        fs::write(root.join("orders.ts"), source).unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![path()],
                ..ChangeBatch::default()
            })
            .unwrap();
        compare(&root, &session, &expected);
    }
    fs::remove_file(root.join("orders.ts")).unwrap();
    session
        .apply_batch(ChangeBatch {
            removed: vec![path()],
            ..ChangeBatch::default()
        })
        .unwrap();
    session.wait_for_links();
    let mut fresh = Store::in_memory().unwrap();
    cold(&root, &mut fresh);
    assert_eq!(
        session.with_store(|s| dump_string(s).unwrap()).unwrap(),
        dump_string(&fresh).unwrap()
    );
    let graph = session.snapshot();
    assert!(!graph.nodes().any(|i| graph.kind(i) == NodeKind::Entry));
}
