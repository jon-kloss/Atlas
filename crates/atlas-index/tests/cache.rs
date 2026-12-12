//! The parse cache in the cold index: hit counts, branch flips, fingerprint
//! and corruption misses, and warm runs against cold runs.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use atlas_graph::Store;
use atlas_index::{IndexOptions, IndexSummary, dump_string, index_cold};

const FILES: usize = 300;
const CHANGED: usize = 200;

fn source(i: usize, variant: u32) -> String {
    format!(
        "/// File {i}.\npub struct S{i} {{ x: u32 }}\nimpl S{i} {{\n    pub fn get{variant}(&self) -> u32 {{ self.x + {variant} }}\n}}\npub fn f{i}_{variant}() {{}}\n"
    )
}

/// A generated repository; files below `CHANGED` take `variant` in their text.
fn write_repo(root: &Path, variant: u32) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"gen\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    for i in 0..FILES {
        let dir = root.join(format!("src/m{}", i % 10));
        std::fs::create_dir_all(&dir).unwrap();
        let v = if i < CHANGED { variant } else { 0 };
        std::fs::write(dir.join(format!("f{i}.rs")), source(i, v)).unwrap();
    }
}

fn index(root: &Path, store: &mut Store, cache: bool) -> IndexSummary {
    let opts = IndexOptions {
        threads: 2,
        batch_files: 64,
        parse_cache: cache,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &AtomicBool::new(false)).expect("index")
}

fn file_store(dir: &Path) -> Store {
    Store::create(&dir.join("index.db")).unwrap()
}

#[test]
fn unchanged_rerun_parses_nothing_and_dumps_identically() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("repo");
    write_repo(&root, 0);
    let mut store = file_store(&t.path().join("a"));
    let first = index(&root, &mut store, true);
    assert_eq!(first.cache_hits, 0);
    assert_eq!(first.cache_misses, first.files_parsed);
    assert!(first.files_parsed >= FILES as u64);
    let dump1 = dump_string(&store).unwrap();

    let second = index(&root, &mut store, true);
    assert_eq!(second.cache_misses, 0, "{second:?}");
    assert_eq!(second.cache_hits, second.files_parsed);
    assert_eq!(second.symbols, first.symbols);
    assert_eq!(dump_string(&store).unwrap(), dump1);

    // A cold run into a fresh store with the cache off gives the same dump.
    let mut cold = file_store(&t.path().join("b"));
    let off = index(&root, &mut cold, false);
    assert_eq!((off.cache_hits, off.cache_misses), (0, off.files_parsed));
    assert_eq!(dump_string(&cold).unwrap(), dump1);
    assert_eq!(cold.cache_entries().unwrap(), 0);
    assert!(store.cache_entries().unwrap() > 0 && store.cache_bytes().unwrap() > 0);
}

#[test]
fn branch_flip_reuses_work() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("repo");
    let mut store = file_store(&t.path().join("a"));
    write_repo(&root, 0);
    let a1 = index(&root, &mut store, true);
    let dump_a = dump_string(&store).unwrap();
    write_repo(&root, 7);
    let b = index(&root, &mut store, true);
    assert_eq!(b.cache_misses, CHANGED as u64, "{b:?}");
    write_repo(&root, 0);
    let a2 = index(&root, &mut store, true);
    assert_eq!(a2.cache_misses, 0, "{a2:?}");
    assert_eq!(a2.cache_hits, a1.files_parsed);
    assert_eq!(dump_string(&store).unwrap(), dump_a);
}

#[test]
fn same_content_at_two_paths() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("repo");
    write_repo(&root, 0);
    std::fs::write(root.join("src/copy.rs"), source(0, 0)).unwrap();
    let mut store = file_store(&t.path().join("a"));
    index(&root, &mut store, true);
    let warm = index(&root, &mut store, true);
    assert_eq!(warm.cache_misses, 0);
    let mut cold = file_store(&t.path().join("b"));
    index(&root, &mut cold, false);
    assert_eq!(dump_string(&store).unwrap(), dump_string(&cold).unwrap());
}

#[test]
fn another_fingerprint_misses_then_is_overwritten() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("repo");
    write_repo(&root, 0);
    let mut store = file_store(&t.path().join("a"));
    let first = index(&root, &mut store, true);
    let dump1 = dump_string(&store).unwrap();
    store
        .raw_connection()
        .execute("UPDATE parse_cache SET fingerprint = fingerprint + 1", [])
        .unwrap();
    let second = index(&root, &mut store, true);
    assert_eq!(second.cache_hits, 0);
    assert_eq!(second.cache_misses, first.files_parsed);
    assert_eq!(dump_string(&store).unwrap(), dump1);
    let third = index(&root, &mut store, true);
    assert_eq!(third.cache_misses, 0);
}

#[test]
fn corrupt_payload_is_a_miss_and_is_replaced() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("repo");
    write_repo(&root, 0);
    let mut store = file_store(&t.path().join("a"));
    let first = index(&root, &mut store, true);
    let dump1 = dump_string(&store).unwrap();
    store
        .raw_connection()
        .execute("UPDATE parse_cache SET payload = x'0102030405'", [])
        .unwrap();
    let second = index(&root, &mut store, true);
    assert_eq!(second.cache_misses, first.files_parsed);
    assert_eq!(dump_string(&store).unwrap(), dump1);
    assert_eq!(index(&root, &mut store, true).cache_misses, 0);
}

#[test]
fn in_memory_store_never_hits_but_works() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("repo");
    write_repo(&root, 0);
    let mut store = Store::in_memory().unwrap();
    let first = index(&root, &mut store, true);
    let second = index(&root, &mut store, true);
    assert_eq!(second.cache_hits, 0);
    assert_eq!(second.cache_misses, first.files_parsed);
    assert!(store.cache_entries().unwrap() > 0);
}
