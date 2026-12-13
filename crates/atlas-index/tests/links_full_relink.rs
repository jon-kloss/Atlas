//! Bug #393: a batch that queues a full relink and also changes a file
//! whose symbols are lost. The update's part of the relink rewrites the
//! stored rows of every file with an edge into a lost symbol; when that file
//! is the changed one, its stored edges also start at lost symbols, which
//! the update deletes, and writing them failed with "edge source ... is not
//! in the store".

use std::path::Path;

use atlas_core::RepoPath;
use atlas_index::{IndexSession, SessionOptions};
use atlas_walk::ChangeBatch;

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

#[test]
fn a_full_relink_with_a_lost_symbol_that_calls_out() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    put(&root, "Cargo.toml", "[package]\nname = \"demo\"\n");
    put(&root, "src/lib.rs", "pub mod util;\npub mod user;\n");
    put(&root, "src/util.rs", "pub fn helper() -> u32 {\n    1\n}\n");
    // `b` calls `a` (an edge into `a`, owned by this file) and `a` calls
    // `helper` (an edge out of `a`).
    put(
        &root,
        "src/user.rs",
        "use crate::util::helper;\n\npub fn a() -> u32 {\n    helper()\n}\n\n\
         pub fn b() -> u32 {\n    a()\n}\n",
    );
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(tmp.path().join("cache")),
        watch: false,
        links: true,
        ..SessionOptions::new(&root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_history();
    s.wait_for_links();

    // `a` is renamed (lost), and the manifest edit queues a full relink.
    put(
        &root,
        "src/user.rs",
        "use crate::util::helper;\n\npub fn a2() -> u32 {\n    helper()\n}\n\n\
         pub fn b() -> u32 {\n    a2()\n}\n",
    );
    put(&root, "Cargo.toml", "[package]\nname = \"demo2\"\n");
    s.apply_batch(ChangeBatch {
        changed: vec![rp("Cargo.toml"), rp("src/user.rs")],
        ..ChangeBatch::default()
    })
    .expect("apply_batch");
    assert!(s.last_link_stats().full);
    s.wait_for_links();

    // Every edge names nodes that exist.
    let dangling: i64 = s
        .with_store(|st| {
            st.raw_connection()
                .query_row(
                    "SELECT count(*) FROM edge e WHERE \
                     NOT EXISTS (SELECT 1 FROM node n WHERE n.id = e.src) OR \
                     NOT EXISTS (SELECT 1 FROM node n WHERE n.id = e.dst)",
                    [],
                    |r| r.get(0),
                )
                .unwrap()
        })
        .unwrap();
    assert_eq!(dangling, 0);
}
