//! The parse guards of `atlas-parse` apply through the cold index exactly as
//! through `parse_each`, and the short-name rule of `atlas-core` matches
//! the symbol extraction.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use atlas_core::{Lang, NodeFlags, NodeKind, RepoPath};
use atlas_graph::Store;
use atlas_index::{IndexOptions, index_cold};
use atlas_parse::{MAX_NESTING, Queries, ThreadCtx, extract_file, parse_each};
use atlas_walk::{WalkOptions, walk};

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

#[test]
fn too_deep_and_over_size_files_match_parse_each() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    write(
        &root,
        ".atlas/atlas.toml",
        b"[index]\nmax_parse_bytes = 4096\n",
    );
    let deep = format!(
        "x = {}1{};\n",
        "(".repeat(MAX_NESTING + 10),
        ")".repeat(MAX_NESTING + 10)
    );
    write(&root, "deep.js", deep.as_bytes());
    let big = "fn f() {}\n".repeat(1000); // 10,000 bytes, over the 4,096 limit
    write(&root, "big.rs", big.as_bytes());
    write(&root, "ok.rs", b"fn ok() {}\n");

    // Through parse_each.
    let walked = walk(&WalkOptions::new(&root));
    let queries = Queries::new().unwrap();
    let got = Mutex::new(Vec::new());
    parse_each(&walked.files, &root, 2, &queries, &|i, fp| {
        got.lock()
            .unwrap()
            .push((walked.files[i].rel_path.clone(), fp));
    })
    .unwrap();
    let got = got.into_inner().unwrap();
    let find = |name: &str| {
        got.iter()
            .find(|(p, _)| p == Path::new(name))
            .map(|(_, fp)| fp)
    };
    assert!(
        find("big.rs").is_none(),
        "parse_each skips an over-size file"
    );
    let deep_fp = find("deep.js").expect("parse_each hands a too-deep file over");
    assert!(deep_fp.outcome.too_deep && deep_fp.symbols.is_empty());
    assert_eq!(find("ok.rs").unwrap().symbols.len(), 1);

    // Through the cold index.
    let mut store = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads: 2,
        ..IndexOptions::new(&root)
    };
    index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
    let node = |p: &str| {
        store
            .node_by_path(&RepoPath::from_bytes(p).unwrap(), NodeKind::File)
            .unwrap()
            .unwrap()
    };
    for p in ["deep.js", "big.rs"] {
        let n = node(p);
        assert!(
            n.flags.contains(NodeFlags::NOT_PARSED),
            "{p}: {:?}",
            n.flags
        );
        assert!(store.symbols_of(n.id).unwrap().is_empty(), "{p}");
    }
    let ok = node("ok.rs");
    assert!(!ok.flags.contains(NodeFlags::NOT_PARSED));
    assert_eq!(store.symbols_of(ok.id).unwrap().len(), 1);
}

#[test]
fn separators_match_the_parse_specs() {
    for lang in Lang::ALL {
        let spec = atlas_parse::lang::spec(lang).map(|s| s.separator);
        assert_eq!(lang.symbol_separator(), spec, "{lang:?}");
    }
}

/// For every symbol extracted from the fixture, the short name derived from
/// the stored qualified name is the name as written.
#[test]
fn short_name_of_qualified_is_the_written_name() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/basic");
    let queries = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&queries);
    let mut checked = 0;
    let walked = walk(&WalkOptions::new(&fixture));
    for f in &walked.files {
        if atlas_parse::lang::spec(f.lang).is_none() {
            continue;
        }
        let bytes = std::fs::read(fixture.join(&f.rel_path)).unwrap();
        for s in extract_file(&mut ctx, f.lang, &bytes).symbols {
            assert_eq!(f.lang.short_name(&s.qualified), s.name, "{:?}", f.rel_path);
            checked += 1;
        }
    }
    assert!(checked > 10, "{checked}");
}
