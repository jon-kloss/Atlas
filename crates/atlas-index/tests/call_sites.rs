//! #644 and #645: compare individual calls and the distinct-line graph.
//! Only the probe resolves references separately. The session indexes the
//! same inert sources normally, including both saves.

use std::collections::BTreeMap;
use std::fs;
use std::sync::atomic::AtomicBool;

use atlas_core::{Confidence, EdgeKind, Lang, NodeId, NodeKind, RefKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{
    IndexOptions, IndexSession, LinkOptions, SessionOptions, index_cold, index_links,
};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};
use atlas_resolve::core::{
    FileInput, Registry, Repo, SymbolIn, SymbolTable, resolve_file, resolve_file_with,
};
use atlas_resolve::lang::typescript::TsResolver;
use atlas_walk::ChangeBatch;

const MAIN: &str = include_str!("fixtures/call_sites/main.ts");
const LEFT: &str = include_str!("fixtures/call_sites/left.ts");
const RIGHT: &str = include_str!("fixtures/call_sites/right.ts");

fn path(name: &str) -> RepoPath {
    RepoPath::from_bytes(name.as_bytes().to_vec()).unwrap()
}

fn symbol(file: &str, name: &str) -> NodeId {
    NodeId::derive(&path(file), name, NodeKind::Symbol)
}

// (caller, target) -> distinct lines, the existing Calls projection.
type Lines = BTreeMap<(NodeId, NodeId), Vec<u32>>;

fn stored(store: &Store, source: &str) -> Lines {
    let file = NodeId::derive(&path("main.ts"), "", NodeKind::File);
    let hash = store.node(file).unwrap().unwrap().content_hash;
    assert_eq!(hash, Some(*blake3::hash(source.as_bytes()).as_bytes()));
    let mut lines = Lines::new();
    store
        .for_each_edge(|e| {
            if e.kind == EdgeKind::Calls {
                let sites = store.sites_of(e.src, e.dst, e.kind).unwrap();
                assert_eq!(e.confidence, Confidence::Resolved);
                assert_eq!(e.count as usize, sites.len());
                assert!(sites.iter().all(|s| s.file == file));
                let at = sites.iter().map(|s| s.line).collect();
                lines.insert((e.src, e.dst), at);
            }
        })
        .unwrap();
    lines
}

// Check the byte address and spelling against the source, then resolve that
// reference with the original scope, bindings, imports and symbol table.
// This gives a test oracle even when two calls have the same target and line.
fn probe(main: &str, expected: &[(u32, u32, &str, NodeId)]) -> Lines {
    let queries = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&queries);
    ctx.refs = true;
    let sources = [("main.ts", main), ("left.ts", LEFT), ("right.ts", RIGHT)];
    let parsed = sources.map(|(name, text)| {
        let p = path(name);
        let parsed = extract_file(&mut ctx, Lang::TypeScript, text.as_bytes());
        let mut bytes = Vec::new();
        parsed.encode(&mut bytes);
        let cached = FileParse::decode(&bytes).unwrap();
        assert_eq!(parsed.refs, cached.refs);
        let symbols: Vec<_> = parsed
            .symbols
            .into_iter()
            .map(|s| SymbolIn {
                id: symbol(name, &s.qualified),
                name: s.name,
                qualified: s.qualified,
                kind: s.kind,
                parent: s.parent,
                exported: s.exported,
                start_line: s.start_line,
                end_line: s.end_line,
            })
            .collect();
        (p, symbols, cached.refs)
    });
    let files = parsed
        .iter()
        .map(|(path, symbols, refs)| FileInput {
            file: NodeId::derive(path, "", NodeKind::File),
            path,
            lang: Lang::TypeScript,
            unit: None,
            flags: Default::default(),
            symbols,
            refs,
        })
        .collect();
    let repo = Repo::new(files, vec![]).unwrap();
    let idx = repo.file_index(&path("main.ts")).unwrap();
    let f = repo.file(idx);
    let mut registry = Registry::baseline();
    registry.register(Box::new(TsResolver::new(Default::default())));
    let table = SymbolTable::build(&repo);
    let prepared = registry.prepare(&repo);
    let calls = f.refs.refs.iter().filter(|r| r.kind == RefKind::Call);
    let mut lines = Lines::new();
    let mut seen = 0;
    for (r, &(line, col, name, dst)) in calls.zip(expected) {
        seen += 1;
        assert_eq!((r.line, r.col, r.name.as_str()), (line, col, name));
        let text = main.lines().nth(line as usize - 1).unwrap();
        let prefix = &text[..col as usize];
        if line == 4 {
            assert_eq!(prefix.chars().count() + 1, prefix.len());
        }
        assert!(text[col as usize..].starts_with(&format!("{name}(")));
        let mut one = f.refs.clone();
        one.refs = vec![r.clone()];
        let resolved = resolve_file_with(&repo, &table, &prepared, idx, &one);
        let mut edges = resolved.edges.iter().filter(|e| e.kind == EdgeKind::Calls);
        let edge = edges.next().unwrap();
        assert!(edges.next().is_none());
        let src = if line == 8 {
            f.file
        } else {
            symbol("main.ts", "run")
        };
        assert_eq!((edge.src, edge.dst), (src, dst));
        assert_eq!(edge.confidence, Confidence::Resolved);
        lines.entry((src, dst)).or_default().push(line);
    }
    assert_eq!(seen, expected.len());
    for at in lines.values_mut() {
        at.dedup();
    }

    let whole = resolve_file(&repo, &table, &prepared, idx);
    let counts = whole.stats.kind_totals(RefKind::Call);
    assert_eq!(counts.seen as usize, expected.len());
    assert_eq!(counts.at(Confidence::Resolved), counts.seen);
    let mut collected = Lines::new();
    for s in whole.sites {
        if s.kind == EdgeKind::Calls {
            collected.entry((s.src, s.dst)).or_default().push(s.line);
        }
    }
    assert_eq!(collected, lines);
    lines
}

type Expected<'a> = (u32, u32, &'a str, NodeId);

fn check_calls(store: &Store, source: &str, expected: &[Expected<'_>]) {
    let file = NodeId::derive(&path("main.ts"), "", NodeKind::File);
    let run = symbol("main.ts", "run");
    let hash = blake3::hash(source.as_bytes());
    let min = Confidence::Likely;
    for src in [run, file] {
        let calls = store.calls_from(src, min, 100).unwrap();
        assert_eq!(calls, store.calls_from(src, min, 100).unwrap());
        assert!(!calls.truncated && calls.unordered.is_empty());
        let mut sites = calls.ordered.iter();
        for &(line, col, _, dst) in expected.iter().filter(|c| (c.0 == 8) == (src == file)) {
            let s = sites.next().unwrap();
            assert_eq!((s.file, s.src, s.kind), (file, src, EdgeKind::Calls));
            assert_eq!(s.position_for(hash.as_bytes()), Some((line, col)));
            assert_eq!(s.candidates.len(), 1);
            assert_eq!(s.candidates[0].dst, dst);
            assert_eq!(s.candidates[0].confidence, Confidence::Resolved);
            let reverse = store.calls_to(dst, min, 100).unwrap();
            assert!(reverse.ordered.contains(s));
            assert_eq!(
                reverse.ordered.len(),
                expected.iter().filter(|c| c.3 == dst).count()
            );
        }
        assert!(sites.next().is_none());
    }
    let first = store.calls_from(run, min, 1).unwrap();
    assert!(first.truncated);
    assert_eq!(first.ordered.len(), 1);
    assert_eq!(first.ordered[0].candidates[0].dst, expected[0].3);
    assert!(
        store
            .calls_from(run, Confidence::Exact, 10)
            .unwrap()
            .ordered
            .is_empty()
    );
}

#[test]
fn same_line_calls_survive_cold_warm_and_incremental_linking() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("left.ts"), LEFT).unwrap();
    fs::write(root.join("right.ts"), RIGHT).unwrap();
    fs::write(root.join("main.ts"), MAIN).unwrap();
    let options = SessionOptions {
        cache_root: Some(tmp.path().join("cache")),
        threads: 2,
        watch: false,
        links: true,
        link_check: true,
        ..SessionOptions::new(&root)
    };
    let session = IndexSession::open(&options, Box::new(|_| {})).unwrap();
    session.wait_for_links();

    let zulu = symbol("left.ts", "zulu");
    let alpha = symbol("left.ts", "alpha");
    let mut calls = vec![
        (4, 9, "zoom", zulu),
        (4, 17, "zoom", zulu),
        (4, 25, "alpha", alpha),
        (5, 4, "hit", symbol("left.ts", "Left.hit")),
        (5, 10, "hit", symbol("right.ts", "Right.hit")),
        (6, 2, "zoom", zulu),
        (8, 0, "zoom", zulu),
    ];
    // Standalone cold link pass and a second pass over the same store.
    let mut db = Store::create(&tmp.path().join("cold.sqlite")).unwrap();
    let cold_options = IndexOptions {
        refs: true,
        threads: 1,
        ..IndexOptions::new(&root)
    };
    let cancel = AtomicBool::new(false);
    index_cold(&cold_options, &mut db, &|_| {}, &cancel).unwrap();
    let links = LinkOptions {
        threads: 1,
        ..LinkOptions::new()
    };
    index_links(&links, &mut db, &|_| {}, &cancel).unwrap();
    check_calls(&db, MAIN, &calls);
    let again = index_links(&links, &mut db, &|_| {}, &cancel).unwrap();
    assert_eq!(again.files_written, 0);
    check_calls(&db, MAIN, &calls);

    let cold = probe(MAIN, &calls);
    assert_eq!(cold[&(symbol("main.ts", "run"), zulu)], [4, 6]);
    let initial = session.with_store(|s| stored(s, MAIN)).unwrap();
    assert_eq!(initial, cold);

    let run = symbol("main.ts", "run");
    let previous = session
        .with_store(|s| {
            check_calls(s, MAIN, &calls);
            s.calls_from(run, Confidence::Likely, 100).unwrap()
        })
        .unwrap();
    session.shutdown();
    let mut session = IndexSession::open(&options, Box::new(|_| {})).unwrap();
    session.wait_for_links();
    session
        .with_store(|s| check_calls(s, MAIN, &calls))
        .unwrap();

    let mut save = |source: &str, expected: &[Expected<'_>]| {
        fs::write(root.join("main.ts"), source).unwrap();
        let batch = ChangeBatch {
            changed: vec![path("main.ts")],
            ..ChangeBatch::default()
        };
        session.apply_batch(batch).unwrap();
        session.wait_for_links();
        session
            .with_store(|s| {
                check_calls(s, source, expected);
                stored(s, source)
            })
            .unwrap()
    };

    // One invocation disappears and the order reverses, invisibly to the line projection.
    let edit = MAIN.replace("zoom(); zoom(); alpha();", "alpha(); zoom();");
    calls.remove(0);
    calls[0] = (4, 9, "alpha", alpha);
    calls[1] = (4, 18, "zoom", zulu);
    assert_eq!(probe(&edit, &calls), cold);
    let changed = blake3::hash(edit.as_bytes());
    assert_eq!(previous.ordered[0].position_for(changed.as_bytes()), None);
    assert_eq!(save(&edit, &calls), cold);

    // Removing the only call on line 6 does change the stored projection.
    let removed = edit.replace("  zoom();\n", "\n");
    calls.retain(|c| c.0 != 6);
    let after = probe(&removed, &calls);
    assert_eq!(after[&(symbol("main.ts", "run"), zulu)], [4]);
    assert_eq!(save(&removed, &calls), after);

    // Removing the source invalidates both directions, including file calls.
    fs::remove_file(root.join("main.ts")).unwrap();
    session
        .apply_batch(ChangeBatch {
            removed: vec![path("main.ts")],
            ..ChangeBatch::default()
        })
        .unwrap();
    session.wait_for_links();
    session
        .with_store(|s| {
            assert!(
                s.calls_to(zulu, Confidence::Possible, 10)
                    .unwrap()
                    .ordered
                    .is_empty()
            );
            assert!(
                s.calls_from(run, Confidence::Possible, 10)
                    .unwrap()
                    .ordered
                    .is_empty()
            );
        })
        .unwrap();
}
