//! Read inert sources through the actual cold and live index. No package
//! installation, project execution or adapter-specific graph construction.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::{Confidence, EdgeKind, NodeId, NodeKind, RepoPath};
use atlas_graph::{Graph, Load, Store};
use atlas_index::{
    IndexEvent, IndexOptions, IndexSession, LinkOptions, SessionOptions, clear_links, dump_string,
    index_cold, index_links, is_cancelled,
};
use atlas_walk::ChangeBatch;

const COMPLETE: &str = "resource_projection";

const WORKER: &str = r#"import { Worker } from "bullmq";
new Worker("orders", consume);
const url = process.env.DB_URL ?? "placeholder";
function consume() { save(); }
function save() {}
import express from "express";
const app = express();
app.post("/work", consume);"#;
const PRODUCER: &str = r#"import { Queue } from "bullmq";
import { Pool } from "pg";
const queue = new Queue("orders");
const db = new Pool();
queue.add("received", order);
db.query("INSERT INTO orders(id) VALUES ($1)", [id]);"#;

const INITIAL: &[&str] = &[
    "shop/create.sql:1 Writes table:orders",
    "shop/producer.ts:5 Sends queue:orders",
    "shop/producer.ts:6 Writes table:orders",
    "shop/worker.ts:2 Receives queue:orders",
    "shop/worker.ts:3 ConfiguredBy env:DB_URL",
    "stock/create.sql:1 Writes table:orders",
    "stock/create.sql:2 Writes table:orders",
    "stock/create.sql:3 Reads table:orders",
];

fn fixture(root: &Path) {
    for unit in ["shop", "stock"] {
        let dir = root.join(unit);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("package.json"), format!(r#"{{"name":"{unit}"}}"#)).unwrap();
        fs::write(dir.join("create.sql"), "CREATE TABLE orders(id int);").unwrap();
    }
    fs::write(root.join("shop/producer.ts"), PRODUCER).unwrap();
    fs::write(root.join("shop/worker.ts"), WORKER).unwrap();
    fs::write(
        root.join("stock/create.sql"),
        "CREATE TABLE orders(id int);\nALTER TABLE orders ADD state text;\nSELECT * FROM orders; SELECT * FROM orders;",
    ).unwrap();
}

fn cold(root: &Path, store: &mut Store, links: bool) {
    let stop = AtomicBool::new(false);
    let options = IndexOptions {
        threads: 1,
        refs: links,
        batch_files: 1,
        text: false,
        ..IndexOptions::new(root)
    };
    index_cold(&options, store, &|_| {}, &stop).unwrap();
    if links {
        let opts = LinkOptions {
            threads: 1,
            measure: false,
            ..LinkOptions::new()
        };
        index_links(&opts, store, &|_| {}, &stop).unwrap();
    }
}

fn verify(store: &Store, graph: &Graph, expected: &[&str]) {
    let mut ids = BTreeSet::new();
    let mut actual = Vec::new();
    let mut edges = Vec::new();
    let mut expected_edges = BTreeSet::new();
    store.for_each_edge(|edge| edges.push(edge)).unwrap();
    for edge in edges {
        let reverse = edge.kind == EdgeKind::Receives;
        let (file, resource) = if reverse {
            (edge.dst, edge.src)
        } else {
            (edge.src, edge.dst)
        };
        let resource = store.node(resource).unwrap().unwrap();
        if resource.kind != NodeKind::Resource {
            continue;
        }
        let file = store.node(file).unwrap().unwrap();
        assert_eq!(file.kind, NodeKind::File);
        assert_eq!(resource.file, None);
        assert_eq!(resource.path, file.path.parent().unwrap());
        assert_eq!(
            resource.id,
            NodeId::derive(&resource.path, &resource.name, NodeKind::Resource)
        );
        let parent = store.node(resource.parent.unwrap()).unwrap().unwrap();
        assert_eq!(parent.kind, NodeKind::Unit);
        assert_eq!(parent.path, resource.path);
        assert_eq!(edge.confidence, Confidence::Likely);
        ids.insert(resource.id);
        expected_edges.insert((edge.src, edge.dst, edge.kind, edge.confidence, edge.count));
        let from = graph.ix(edge.src).unwrap();
        let to = graph.ix(edge.dst).unwrap();
        assert!(graph.out.row(from).any(|i| graph.out.target[i] == to
            && graph.out.kind[i] == edge.kind
            && graph.out.count[i] == edge.count));
        assert!(
            graph
                .inc
                .row(to)
                .any(|i| graph.inc.target[i] == from && graph.inc.kind[i] == edge.kind)
        );
        let sites = store.sites_of(edge.src, edge.dst, edge.kind).unwrap();
        assert_eq!(sites.len(), edge.count as usize);
        for site in sites {
            assert_eq!(site.file, file.id);
            actual.push(format!(
                "{}:{} {:?} {}",
                file.path.display(),
                site.line,
                site.kind,
                resource.name
            ));
        }
    }
    actual.sort();
    assert_eq!(actual, expected);
    let mut stored = BTreeSet::new();
    store
        .for_each_node(&[NodeKind::Resource], |n| {
            stored.insert(n.id);
        })
        .unwrap();
    assert_eq!(stored, ids, "orphan resource in storage");
    let live: BTreeSet<_> = graph
        .nodes()
        .filter(|&ix| graph.kind(ix) == NodeKind::Resource)
        .map(|ix| graph.id(ix))
        .collect();
    assert_eq!(live, ids, "stale resource in memory");
    let mut actual_edges = BTreeSet::new();
    for src in graph.nodes() {
        for i in graph.out.row(src) {
            let dst = graph.out.target[i];
            if graph.kind(src) == NodeKind::Resource || graph.kind(dst) == NodeKind::Resource {
                actual_edges.insert((
                    graph.id(src),
                    graph.id(dst),
                    graph.out.kind[i],
                    graph.out.confidence[i],
                    graph.out.count[i],
                ));
            }
        }
    }
    assert_eq!(
        actual_edges, expected_edges,
        "stale resource edge in memory"
    );
}

fn check_handler(store: &Store) {
    let path = RepoPath::try_from("shop/worker.ts").unwrap();
    let file = store.node_by_path(&path, NodeKind::File).unwrap().unwrap();
    let symbols = store.symbols_of(file.id).unwrap();
    let handler = symbols.iter().find(|s| s.name == "consume").unwrap();
    let calls = store
        .calls_from(handler.id, Confidence::Likely, 10)
        .unwrap();
    assert_eq!(calls.ordered.len(), 1);
    assert_eq!(
        calls.ordered[0]
            .position_for(&file.content_hash.unwrap())
            .unwrap()
            .0,
        4
    );

    let entries = store.entries_of(file.id).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "POST /work");
    let traffic = store.edges_to(entries[0].id).unwrap();
    assert_eq!(traffic.len(), 1);
    assert_eq!(
        (traffic[0].src, traffic[0].kind),
        (handler.id, EdgeKind::Receives)
    );
}

fn compare(root: &Path, session: &IndexSession, links: bool, expected: &[&str]) {
    session.wait_for_links();
    let mut fresh = Store::in_memory().unwrap();
    cold(root, &mut fresh, links);
    verify(
        &fresh,
        &Graph::load(&fresh, Load::Structure).unwrap(),
        expected,
    );
    let graph = session.snapshot();
    session
        .with_store(|store| {
            verify(store, &graph, expected);
            if links && expected.iter().any(|s| s.starts_with("shop/worker.ts:")) {
                check_handler(store);
            }
        })
        .unwrap();
}

#[test]
fn resource_sites_survive_the_resolver_and_its_removal() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut store = Store::in_memory().unwrap();
    for _ in 0..2 {
        cold(tmp.path(), &mut store, true);
        verify(
            &store,
            &Graph::load(&store, Load::Structure).unwrap(),
            INITIAL,
        );
        check_handler(&store);
    }
    clear_links(&mut store).unwrap();
    verify(
        &store,
        &Graph::load(&store, Load::Structure).unwrap(),
        INITIAL,
    );
}

#[test]
fn deleting_a_receive_key_removes_only_the_consumers_sites() {
    let tmp = tempfile::tempdir().unwrap();
    fixture(tmp.path());
    let mut store = Store::in_memory().unwrap();
    cold(tmp.path(), &mut store, true);
    let queue = NodeId::derive(
        &RepoPath::try_from("shop").unwrap(),
        "queue:orders",
        NodeKind::Resource,
    );
    let edges = store.edges_from(queue).unwrap();
    assert_eq!(edges.len(), 1);
    let consumer = edges[0].dst;
    store
        .write(|tx| tx.delete_edges(&[(queue, consumer, EdgeKind::Receives)]))
        .unwrap();
    assert!(
        store
            .sites_of(queue, consumer, EdgeKind::Receives)
            .unwrap()
            .is_empty()
    );
    let mut expected = INITIAL.to_vec();
    expected.retain(|line| !line.contains(" Receives "));
    verify(
        &store,
        &Graph::load(&store, Load::Structure).unwrap(),
        &expected,
    );
    check_handler(&store);
}

#[test]
fn an_existing_index_without_resource_rows_is_backfilled_on_open() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let cache = tmp.path().join("cache");
    fixture(&root);
    let opts = SessionOptions {
        threads: 1,
        cache_root: Some(cache.clone()),
        watch: false,
        links: true,
        ..SessionOptions::new(&root)
    };
    let first = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    first.wait_for_links();
    first.shutdown();
    // Simulate the preceding release: keep file hashes, symbols, Express
    // entries, ordered calls, resolver sites and parse-cache hits unchanged.
    let dir = atlas_graph::location::repo_dir_for(&cache, &root).unwrap();
    {
        let mut store = Store::open(&atlas_graph::location::index_path(&dir)).unwrap();
        let mut files = Vec::new();
        let mut resources = Vec::new();
        store
            .for_each_node(&[NodeKind::File], |n| files.push(n.id))
            .unwrap();
        store
            .for_each_node(&[NodeKind::Resource], |n| resources.push(n.id))
            .unwrap();
        assert!(!resources.is_empty());
        store
            .raw_connection()
            .execute("DELETE FROM meta WHERE key = ?1", [COMPLETE])
            .unwrap();
        store
            .write(|tx| {
                for file in files {
                    tx.replace_resource_edges(file, &[], &[])?;
                }
                tx.delete_nodes(&resources)
            })
            .unwrap();
        check_handler(&store);
    }
    let session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    compare(&root, &session, true, INITIAL);
    session.with_store(assert_complete).unwrap();
    session.shutdown();
    let warm = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    compare(&root, &warm, true, INITIAL);
    assert_eq!(warm.last_stats().files_parsed, 0);
}

fn assert_complete(store: &Store) {
    assert_eq!(store.meta(COMPLETE).unwrap().as_deref(), Some("1"));
    assert!(!dump_string(store).unwrap().contains(COMPLETE));
}

#[test]
fn a_cancelled_refresh_is_retried_even_with_no_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let cache = tmp.path().join("cache");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("app.ts"), "const message = process.env.PORT;").unwrap();
    fs::write(root.join("empty.sql"), "-- INSERT INTO missing").unwrap();
    let opts = SessionOptions {
        threads: 1,
        cache_root: Some(cache.clone()),
        watch: false,
        links: false,
        ..SessionOptions::new(&root)
    };
    let first = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    first.with_store(assert_complete).unwrap();
    let graph = first.snapshot();
    assert!(graph.nodes().any(|ix| graph.kind(ix) == NodeKind::Resource));
    first.shutdown();
    // The first batch commits the new hash, but cancellation leaves the
    // stale site. Reopening must replace that site's owner with zero hits.
    fs::write(root.join("app.ts"), "const message = 'process.env.PORT';").unwrap();
    let dir = atlas_graph::location::repo_dir_for(&cache, &root).unwrap();
    {
        let mut store = Store::open(&atlas_graph::location::index_path(&dir)).unwrap();
        let stop = AtomicBool::new(false);
        let options = IndexOptions {
            threads: 1,
            ..IndexOptions::new(&root)
        };
        let result = index_cold(
            &options,
            &mut store,
            &|event| {
                if matches!(event, IndexEvent::FilesReady { .. }) {
                    stop.store(true, Ordering::Relaxed);
                }
            },
            &stop,
        );
        assert!(is_cancelled(&result.unwrap_err()));
        assert_ne!(store.meta(COMPLETE).unwrap().as_deref(), Some("1"));
    }
    for attempt in 0..2 {
        let session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
        session.with_store(assert_complete).unwrap();
        compare(&root, &session, false, &[]);
        assert_eq!(session.last_stats().files_parsed, 0);
        if attempt == 1 {
            assert_eq!(session.last_stats().rows_changed, 0);
        }
        session.shutdown();
    }
}

#[test]
fn warm_edits_drop_only_the_last_owners_resource() {
    for links in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        fixture(&root);
        let opts = SessionOptions {
            threads: 1,
            cache_root: Some(tmp.path().join("cache")),
            watch: false,
            links,
            ..SessionOptions::new(&root)
        };
        let first = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
        compare(&root, &first, links, INITIAL);
        first.shutdown();
        let mut session = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
        compare(&root, &session, links, INITIAL);
        let path = RepoPath::try_from("shop/worker.ts").unwrap();
        fs::write(path.to_os(&root), WORKER.replace("orders", "returns")).unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![path.clone()],
                ..ChangeBatch::default()
            })
            .unwrap();
        let mut edited = INITIAL.to_vec();
        edited[3] = "shop/worker.ts:2 Receives queue:returns";
        compare(&root, &session, links, &edited);
        fs::remove_file(path.to_os(&root)).unwrap();
        session
            .apply_batch(ChangeBatch {
                removed: vec![path],
                ..ChangeBatch::default()
            })
            .unwrap();
        edited.retain(|line| !line.starts_with("shop/worker.ts:"));
        compare(&root, &session, links, &edited);
        fs::write(root.join("shop/create.sql"), "-- removed").unwrap();
        session
            .apply_batch(ChangeBatch {
                changed: vec![RepoPath::try_from("shop/create.sql").unwrap()],
                ..ChangeBatch::default()
            })
            .unwrap();
        edited.retain(|line| !line.starts_with("shop/create.sql:"));
        compare(&root, &session, links, &edited);
    }
}
