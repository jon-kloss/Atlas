//! Bug #393: a batch that queues a full relink and also changes a file
//! whose symbols are lost. The update's part of the relink rewrites the
//! stored rows of every file with an edge into a lost symbol; when that file
//! is the changed one, its stored edges also start at lost symbols, which
//! the update deletes, and writing them failed with "edge source ... is not
//! in the store". A changed file whose lost symbol only calls out must not
//! keep those edges either. Checked right after the update, before the
//! background relink rewrites every file.

use std::path::{Path, PathBuf};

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

struct Case {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    s: IndexSession,
}

/// A crate where `user.rs` holds `user`, then a session with links on.
fn open(user: &str) -> Case {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    put(&root, "Cargo.toml", "[package]\nname = \"demo\"\n");
    put(&root, "src/lib.rs", "pub mod util;\npub mod user;\n");
    put(&root, "src/util.rs", "pub fn helper() -> u32 {\n    1\n}\n");
    put(&root, "src/user.rs", user);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(tmp.path().join("cache")),
        watch: false,
        links: true,
        ..SessionOptions::new(&root)
    };
    let s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_history();
    s.wait_for_links();
    Case { _tmp: tmp, root, s }
}

/// Edges and sites that name a node not in the store.
fn dangling(s: &IndexSession) -> i64 {
    s.with_store(|st| {
        st.raw_connection()
            .query_row(
                "SELECT (SELECT count(*) FROM edge e WHERE \
                   NOT EXISTS (SELECT 1 FROM node n WHERE n.id = e.src) OR \
                   NOT EXISTS (SELECT 1 FROM node n WHERE n.id = e.dst)) + \
                 (SELECT count(*) FROM edge_site e WHERE \
                   NOT EXISTS (SELECT 1 FROM node n WHERE n.id = e.src) OR \
                   NOT EXISTS (SELECT 1 FROM node n WHERE n.id = e.dst))",
                [],
                |r| r.get(0),
            )
            .unwrap()
    })
    .unwrap()
}

/// Rewrite `user.rs` and edit the manifest (a full relink) in one batch.
fn rename_with_relink(c: &mut Case, user: &str) {
    let sites =
        c.s.with_store(|st| {
            st.raw_connection()
                .query_row("SELECT count(*) FROM edge_site", [], |r| r.get::<_, i64>(0))
                .unwrap()
        })
        .unwrap();
    assert!(sites > 0, "the fixture has links");
    put(&c.root, "src/user.rs", user);
    put(&c.root, "Cargo.toml", "[package]\nname = \"demo2\"\n");
    c.s.apply_batch(ChangeBatch {
        changed: vec![rp("Cargo.toml"), rp("src/user.rs")],
        ..ChangeBatch::default()
    })
    .expect("apply_batch");
    assert!(c.s.last_link_stats().full);
    assert_eq!(dangling(&c.s), 0, "after the update");
    c.s.wait_for_links();
    assert_eq!(dangling(&c.s), 0, "after the background relink");
}

#[test]
fn a_full_relink_with_a_lost_symbol_that_is_called_and_calls_out() {
    // `b` calls `a` (an edge into `a`, owned by this file) and `a` calls
    // `helper` (an edge out of `a`); `a` is renamed.
    let mut c = open(
        "use crate::util::helper;\n\npub fn a() -> u32 {\n    helper()\n}\n\n\
         pub fn b() -> u32 {\n    a()\n}\n",
    );
    rename_with_relink(
        &mut c,
        "use crate::util::helper;\n\npub fn a2() -> u32 {\n    helper()\n}\n\n\
         pub fn b() -> u32 {\n    a2()\n}\n",
    );
}

#[test]
fn a_full_relink_with_a_lost_symbol_that_only_calls_out() {
    let mut c = open("use crate::util::helper;\n\npub fn a() -> u32 {\n    helper()\n}\n");
    rename_with_relink(
        &mut c,
        "use crate::util::helper;\n\npub fn a2() -> u32 {\n    helper()\n}\n",
    );
}
