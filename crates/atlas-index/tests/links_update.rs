//! Incremental re-resolution (story #306): which files a save re-resolves,
//! edges into removed nodes, the background pass for wide changes, the
//! listener, and timing (ignored). Every step is also checked against the
//! cold index followed by the resolve stage, run on a copy of the store
//! taken before the step; `tests/update.rs` runs its scenarios with links on.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use atlas_core::{NodeId, NodeKind, RepoPath};
use atlas_graph::{Graph, Load, Store};
use atlas_index::{
    IndexOptions, IndexSession, LinkChange, LinkOptions, REFERRERS_NOW, SessionOptions,
    dump_string, index_cold, index_links,
};
use atlas_walk::ChangeBatch;

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

struct Repo {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    cache: PathBuf,
    scratch: PathBuf,
}

fn new_repo() -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let cache = tmp.path().join("cache");
    let scratch = tmp.path().join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    Repo {
        _tmp: tmp,
        root,
        cache,
        scratch,
    }
}

/// A Rust crate: `util.rs` defines `helper` and `other`; `users` files call
/// `helper`, `waiting` files call `assist` (defined nowhere yet), and
/// `plain` files call neither.
fn crate_repo(users: usize, waiting: usize, plain: usize) -> Repo {
    let r = new_repo();
    put(&r.root, "Cargo.toml", "[package]\nname = \"demo\"\n");
    let mut lib = String::from("pub mod util;\n");
    put(
        &r.root,
        "src/util.rs",
        "pub fn helper() -> u32 {\n    1\n}\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    for i in 0..users {
        lib.push_str(&format!("pub mod u{i};\n"));
        put(
            &r.root,
            &format!("src/u{i}.rs"),
            &format!("use crate::util::helper;\n\npub fn f{i}() -> u32 {{\n    helper()\n}}\n"),
        );
    }
    for i in 0..waiting {
        lib.push_str(&format!("pub mod w{i};\n"));
        put(
            &r.root,
            &format!("src/w{i}.rs"),
            &format!("pub fn g{i}() -> u32 {{\n    assist()\n}}\n"),
        );
    }
    for i in 0..plain {
        lib.push_str(&format!("pub mod p{i};\n"));
        put(
            &r.root,
            &format!("src/p{i}.rs"),
            &format!("pub fn h{i}() -> u32 {{\n    {i}\n}}\n"),
        );
    }
    put(&r.root, "src/lib.rs", &lib);
    r
}

fn open_with(r: &Repo, on_links: Option<atlas_index::LinkListener>) -> IndexSession {
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        watch: false,
        links: true,
        on_links,
        // Story #410: every resolve on the kept resolver state is compared
        // with a fresh build, in every test here and in release runs too.
        link_check: true,
        ..SessionOptions::new(&r.root)
    };
    let s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_history();
    s.wait_for_links();
    s
}

fn open(r: &Repo) -> IndexSession {
    open_with(r, None)
}

/// The dump and the name index.
fn full_dump(st: &Store) -> String {
    // `links_version` counts link writes, which differ between the two
    // paths; the links themselves are compared.
    let mut d: String = dump_string(st)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("meta links_version "))
        .map(|l| format!("{l}\n"))
        .collect();
    let mut q = st
        .raw_connection()
        .prepare(
            "SELECT r.name, coalesce(n.hash, -1) FROM ref_name r \
                 LEFT JOIN node n ON n.id = r.file ORDER BY r.name, n.hash",
        )
        .unwrap();
    let rows = q
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .unwrap();
    for r in rows {
        let (n, f) = r.unwrap();
        d.push_str(&format!("ref_name {n:x} {f:x}\n"));
    }
    // Compare the companion evidence too, including stale or orphan rows.
    let mut q = st
        .raw_connection()
        .prepare(
            "SELECT f.hash, a.hash, b.hash, c.line, c.byte_col, c.confidence, hex(v.content_hash) \
         FROM call_site c LEFT JOIN node f ON f.id = c.file \
         LEFT JOIN node a ON a.id = c.src LEFT JOIN node b ON b.id = c.dst \
         LEFT JOIN call_revision v ON v.file = c.file ORDER BY 1,2,3,4,5",
        )
        .unwrap();
    let rows = q
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, u32>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, u8>(5)?,
                r.get::<_, String>(6)?,
            ))
        })
        .unwrap();
    for row in rows {
        d.push_str(&format!("call {:?}\n", row.unwrap()));
    }
    d
}

fn cold_into(store: &mut Store, root: &Path) {
    let opts = IndexOptions {
        threads: 2,
        refs: true,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &AtomicBool::new(false)).unwrap();
    let lo = LinkOptions {
        threads: 2,
        // The session never measures (story #312): incremental link
        // updates leave measures to the next full run.
        measure: false,
        ..LinkOptions::new()
    };
    index_links(&lo, store, &|_| {}, &AtomicBool::new(false)).unwrap();
}

fn snapshot(s: &IndexSession, dir: &Path) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = dir.join(format!("snap-{n}.sqlite"));
    let text = p.to_string_lossy().into_owned();
    s.with_store(|st| {
        st.raw_connection()
            .execute("VACUUM INTO ?1", [text.as_str()])
            .unwrap()
    })
    .unwrap();
    p
}

fn assert_same(got: &str, want: &str, what: &str) {
    if got != want {
        let g: BTreeSet<&str> = got.lines().collect();
        let w: BTreeSet<&str> = want.lines().collect();
        let mut msg = String::new();
        for l in w.difference(&g) {
            msg.push_str(&format!("- {l}\n"));
        }
        for l in g.difference(&w) {
            msg.push_str(&format!("+ {l}\n"));
        }
        panic!("{what}: differs from the cold index (- cold, + incremental):\n{msg}");
    }
}

type EdgeKey = (NodeId, NodeId, u8, u8, u32);

fn edges_of(g: &Graph) -> BTreeSet<EdgeKey> {
    let mut out = BTreeSet::new();
    for n in g.nodes().filter(|&n| g.is_live(n)) {
        for i in g.out.row(n) {
            let d = g.out.target[i];
            if g.is_live(d) {
                out.insert((
                    g.id(n),
                    g.id(d),
                    g.out.kind[i].value(),
                    g.out.confidence[i].value(),
                    g.out.count[i],
                ));
            }
        }
    }
    out
}

fn assert_edges_match_store(s: &IndexSession, what: &str) {
    let fresh = s
        .with_store(|st| {
            let mut g = Graph::load(st, Load::Structure).unwrap();
            g.load_edges(st).unwrap();
            g
        })
        .unwrap();
    let live = s.graph().read().unwrap();
    assert_eq!(edges_of(&live), edges_of(&fresh), "{what}: in-memory edges");
}

/// Apply `batch`, let the background pass finish, and compare with the
/// cold index plus resolve stage on the store as it was before.
fn step(s: &mut IndexSession, r: &Repo, batch: ChangeBatch, what: &str) {
    let snap = snapshot(s, &r.scratch);
    s.apply_batch(batch).expect(what);
    s.wait_for_links();
    let mut cold = Store::open(&snap).unwrap();
    cold_into(&mut cold, &r.root);
    assert_same(&s.with_store(full_dump).unwrap(), &full_dump(&cold), what);
    assert_edges_match_store(s, what);
}

fn changed(paths: &[&str]) -> ChangeBatch {
    ChangeBatch {
        changed: paths.iter().map(|p| rp(p)).collect(),
        ..ChangeBatch::default()
    }
}

fn file_id(s: &IndexSession, path: &str) -> NodeId {
    s.with_store(|st| {
        st.node_by_path(&rp(path), NodeKind::File)
            .unwrap()
            .unwrap()
            .id
    })
    .unwrap()
}

fn ids(s: &IndexSession, paths: &[String]) -> Vec<NodeId> {
    let mut v: Vec<NodeId> = paths.iter().map(|p| file_id(s, p)).collect();
    v.sort_unstable();
    v
}

/// Ids of every node an edge or a site names, in the store.
fn named_by_links(s: &IndexSession) -> BTreeSet<NodeId> {
    s.with_store(|st| {
        let mut out = BTreeSet::new();
        st.for_each_edge(|e| {
            out.insert(e.src);
            out.insert(e.dst);
        })
        .unwrap();
        st.for_each_site(|x| {
            out.insert(x.src);
            out.insert(x.dst);
            out.insert(x.file);
        })
        .unwrap();
        out
    })
    .unwrap()
}

#[test]
fn a_body_only_save_re_resolves_that_file_alone() {
    let r = crate_repo(5, 0, 3);
    let mut s = open(&r);
    let util = file_id(&s, "src/util.rs");
    put(
        &r.root,
        "src/util.rs",
        "pub fn helper() -> u32 {\n    let x = 40;\n    x + 2\n}\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    step(&mut s, &r, changed(&["src/util.rs"]), "body");
    let st = s.last_link_stats();
    assert_eq!(st.resolved, vec![util], "{st:?}");
    assert_eq!(st.referrers, 0);
    assert!(!st.full && st.deferred == 0 && st.pending == 0, "{st:?}");
}

/// Story #410: a save that only moves lines inside bodies keeps the symbol
/// table and the prepared resolvers; a save that changes what they read
/// builds them again. Each step is compared with a cold index, and every
/// resolve on the kept state with one on a fresh build (`link_check`).
#[test]
fn a_save_that_only_moves_lines_keeps_the_resolver_state() {
    let r = crate_repo(3, 0, 2);
    put(
        &r.root,
        "src/nest.rs",
        "use crate::util::other;\n\nmod inner {\n    use crate::util::helper;\n\n    pub fn z() -> u32 {\n        helper()\n    }\n}\n\npub fn y() -> u32 {\n    inner::z() + other()\n}\n",
    );
    let mut lib = std::fs::read_to_string(r.root.join("src/lib.rs")).unwrap();
    lib.push_str("pub mod nest;\n");
    put(&r.root, "src/lib.rs", &lib);
    let mut s = open(&r);
    s.wait_for_links();
    // `want_kept`: the state was kept as it was or patched (story #416),
    // not built again; `patched`: it was patched.
    let kept = |s: &IndexSession, what: &str, want_kept: bool| {
        let st = s.last_link_stats();
        assert!(!st.full, "{what}: {st:?}");
        assert_eq!(!st.rebuilt, want_kept, "{what}: {st:?}");
        if want_kept {
            assert!(st.checked >= 1, "{what}: {st:?}");
        }
    };
    let patched = |s: &IndexSession, what: &str| {
        let st = s.last_link_stats();
        kept(s, what, true);
        assert_eq!(st.patched, 1, "{what}: {st:?}");
        assert_eq!(st.states_rebuilt, 0, "{what}: {st:?}");
    };
    // Lines added inside a body: `other` moves down.
    put(
        &r.root,
        "src/util.rs",
        "pub fn helper() -> u32 {\n    let x = 40;\n\n    x + 2\n}\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    step(&mut s, &r, changed(&["src/util.rs"]), "util body");
    kept(&s, "util body", true);
    // Lines added above an inline module and inside its function.
    put(
        &r.root,
        "src/nest.rs",
        "use crate::util::other;\n\n\nmod inner {\n    use crate::util::helper;\n\n    pub fn z() -> u32 {\n        let k = 1;\n        helper() + k\n    }\n}\n\npub fn y() -> u32 {\n    inner::z() + other()\n}\n",
    );
    step(&mut s, &r, changed(&["src/nest.rs"]), "nest body");
    kept(&s, "nest body", true);
    // The `use` moves out of the inline module: patched.
    put(
        &r.root,
        "src/nest.rs",
        "use crate::util::other;\nuse crate::util::helper;\n\nmod inner {\n    pub fn z() -> u32 {\n        super::helper()\n    }\n}\n\npub fn y() -> u32 {\n    inner::z() + other()\n}\n",
    );
    step(&mut s, &r, changed(&["src/nest.rs"]), "nest use moved");
    patched(&s, "nest use moved");
    // A body save again: kept.
    put(
        &r.root,
        "src/nest.rs",
        "use crate::util::other;\nuse crate::util::helper;\n\nmod inner {\n    pub fn z() -> u32 {\n        super::helper() + 1\n    }\n}\n\n\npub fn y() -> u32 {\n    inner::z() + other()\n}\n",
    );
    step(&mut s, &r, changed(&["src/nest.rs"]), "nest body again");
    kept(&s, "nest body again", true);
    // A new function: patched.
    put(
        &r.root,
        "src/util.rs",
        "pub fn helper() -> u32 {\n    1\n}\n\npub fn other() -> u32 {\n    2\n}\n\npub fn third() -> u32 {\n    helper()\n}\n",
    );
    step(&mut s, &r, changed(&["src/util.rs"]), "new function");
    patched(&s, "new function");
}

/// Story #438: a save whose only change for links is a flag no resolver
/// reads (here `PARSE_ERRORS`, a line that is a syntax error and gives no
/// symbol, import or reference) keeps the resolver state as it was and
/// re-resolves that file alone, in Python (whose types a patch builds
/// again) and in Rust. Each step is compared with a cold index, and every
/// resolve on the kept state with one on a fresh build (`link_check`).
#[test]
fn a_parse_error_alone_keeps_the_resolver_state() {
    let r = crate_repo(3, 0, 1);
    put(&r.root, "py/pkg/__init__.py", "");
    let util_py = "class Helper:\n    def run(self):\n        return 1\n\n\ndef helper():\n    return Helper()\n";
    put(&r.root, "py/pkg/util.py", util_py);
    for i in 0..3 {
        put(
            &r.root,
            &format!("py/pkg/u{i}.py"),
            "from pkg.util import Helper, helper\n\n\nclass Sub(Helper):\n    pass\n\n\ndef f():\n    h: Helper = helper()\n    return h.run()\n",
        );
    }
    let mut s = open(&r);
    let flagged = |s: &IndexSession, path: &str| {
        s.with_store(|st| {
            st.node_by_path(&rp(path), NodeKind::File)
                .unwrap()
                .unwrap()
                .flags
                .contains(atlas_core::NodeFlags::PARSE_ERRORS)
        })
        .unwrap()
    };
    let kept_alone = |s: &IndexSession, id: NodeId, what: &str| {
        let st = s.last_link_stats();
        assert!(!st.full && !st.rebuilt, "{what}: {st:?}");
        assert_eq!(st.patched, 0, "{what}: {st:?}");
        assert_eq!(st.resolved, vec![id], "{what}: {st:?}");
        assert_eq!(st.referrers, 0, "{what}: {st:?}");
        assert!(st.checked >= 1, "{what}: {st:?}");
    };
    let py = file_id(&s, "py/pkg/util.py");
    let util_rs = std::fs::read_to_string(r.root.join("src/util.rs")).unwrap();
    let rs = file_id(&s, "src/util.rs");
    for (path, id, body, bad) in [
        ("py/pkg/util.py", py, util_py, "\n// not python\n"),
        ("src/util.rs", rs, util_rs.as_str(), "\n# not rust\n"),
    ] {
        put(&r.root, path, &format!("{body}{bad}"));
        step(&mut s, &r, changed(&[path]), "syntax error");
        assert!(flagged(&s, path), "{path}: the flag is set");
        kept_alone(&s, id, path);
        put(&r.root, path, body);
        step(&mut s, &r, changed(&[path]), "syntax error gone");
        assert!(!flagged(&s, path), "{path}: the flag is cleared");
        kept_alone(&s, id, path);
    }
    // A flag links read (`GENERATED`, one of `UNPARSED`: the parse no
    // longer reads the file) still patches the state and re-resolves the
    // files with an edge into it, both ways.
    for (body, generated) in [
        (format!("// @generated\n{util_rs}"), true),
        (util_rs, false),
    ] {
        put(&r.root, "src/util.rs", &body);
        step(&mut s, &r, changed(&["src/util.rs"]), "generated");
        let g = s
            .with_store(|st| {
                st.node_by_path(&rp("src/util.rs"), NodeKind::File)
                    .unwrap()
                    .unwrap()
                    .flags
                    .contains(atlas_core::NodeFlags::GENERATED)
            })
            .unwrap();
        assert_eq!(g, generated, "the flag follows the header");
        let st = s.last_link_stats();
        assert!(!st.full, "{st:?}");
        assert!(st.rebuilt || st.patched == 1, "{st:?}");
        assert!(st.referrers >= 3, "{st:?}");
    }
}

#[test]
fn renaming_a_function_re_resolves_exactly_its_referrers() {
    let r = crate_repo(6, 3, 4);
    let mut s = open(&r);
    let util = file_id(&s, "src/util.rs");
    put(
        &r.root,
        "src/util.rs",
        "pub fn assist() -> u32 {\n    1\n}\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    step(&mut s, &r, changed(&["src/util.rs"]), "rename");
    let st = s.last_link_stats();
    let mut want: Vec<String> = (0..6).map(|i| format!("src/u{i}.rs")).collect();
    want.extend((0..3).map(|i| format!("src/w{i}.rs")));
    let mut want = ids(&s, &want);
    assert_eq!(st.referrers, want.len() as u64, "{st:?}");
    want.push(util);
    want.sort_unstable();
    assert_eq!(st.resolved, want, "{st:?}");
    // The waiting files now reach `assist`.
    let to_util: usize = s
        .with_store(|st| {
            st.symbols_of(util)
                .unwrap()
                .iter()
                .map(|x| st.edges_to(x.id).unwrap().len())
                .sum()
        })
        .unwrap();
    assert_eq!(to_util, 3);
}

#[test]
fn deleting_a_file_leaves_no_edge_into_it_at_once() {
    let r = crate_repo(4, 0, 2);
    let mut s = open(&r);
    let util = file_id(&s, "src/util.rs");
    let syms: Vec<NodeId> = s
        .with_store(|st| st.symbols_of(util).unwrap().iter().map(|x| x.id).collect())
        .unwrap();
    assert!(named_by_links(&s).contains(&util));
    std::fs::remove_file(r.root.join("src/util.rs")).unwrap();
    let snap = snapshot(&s, &r.scratch);
    s.apply_batch(ChangeBatch {
        removed: vec![rp("src/util.rs")],
        ..ChangeBatch::default()
    })
    .unwrap();
    // Before any background step.
    let named = named_by_links(&s);
    assert!(!named.contains(&util));
    assert!(syms.iter().all(|x| !named.contains(x)));
    {
        let g = s.graph().read().unwrap();
        assert!(edges_of(&g).iter().all(|e| e.0 != util && e.1 != util));
    }
    s.wait_for_links();
    let mut cold = Store::open(&snap).unwrap();
    cold_into(&mut cold, &r.root);
    assert_same(
        &s.with_store(full_dump).unwrap(),
        &full_dump(&cold),
        "delete",
    );
    assert_edges_match_store(&s, "delete");
}

#[test]
fn a_new_definition_of_a_used_name_turns_likely_edges_into_candidates() {
    // Python: no import, so the unique-name step answers.
    let r = new_repo();
    put(&r.root, "pyproject.toml", "[project]\nname = \"p\"\n");
    put(&r.root, "a.py", "def shared():\n    return 1\n");
    put(&r.root, "b.py", "def use():\n    return shared()\n");
    put(&r.root, "c.py", "def other():\n    return 2\n");
    let mut s = open(&r);
    put(&r.root, "d.py", "def shared():\n    return 3\n");
    step(&mut s, &r, changed(&["d.py"]), "second definition");
    let b = file_id(&s, "b.py");
    assert!(s.last_link_stats().resolved.contains(&b));
    std::fs::remove_file(r.root.join("d.py")).unwrap();
    step(
        &mut s,
        &r,
        ChangeBatch {
            removed: vec![rp("d.py")],
            ..ChangeBatch::default()
        },
        "back to one",
    );
}

#[test]
fn a_wide_rename_defers_referrers_and_drops_dead_edges_at_once() {
    let n = REFERRERS_NOW + 30;
    let r = crate_repo(n, 0, 2);
    let mut s = open(&r);
    let util = file_id(&s, "src/util.rs");
    let helper = s
        .with_store(|st| {
            st.symbols_of(util)
                .unwrap()
                .into_iter()
                .find(|x| x.name == "helper")
                .unwrap()
                .id
        })
        .unwrap();
    assert_eq!(
        s.with_store(|st| st.edges_to(helper).unwrap().len())
            .unwrap(),
        n
    );
    put(
        &r.root,
        "src/util.rs",
        "pub fn assist() -> u32 {\n    1\n}\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    let snap = snapshot(&s, &r.scratch);
    s.apply_batch(changed(&["src/util.rs"])).unwrap();
    let st = s.last_link_stats();
    assert_eq!(st.resolved, vec![util], "{st:?}");
    assert_eq!(st.deferred, n as u64, "{st:?}");
    assert!(st.killed >= n as u64, "{st:?}");
    // The edges into the removed symbol are gone already.
    assert!(!named_by_links(&s).contains(&helper));
    s.wait_for_links();
    let bg = s.last_background_link_stats();
    assert!(bg.background && bg.pending == 0, "{bg:?}");
    let mut cold = Store::open(&snap).unwrap();
    cold_into(&mut cold, &r.root);
    assert_same(&s.with_store(full_dump).unwrap(), &full_dump(&cold), "wide");
    assert_edges_match_store(&s, "wide");
}

#[test]
fn listeners_hear_which_files_changed() {
    let heard: Arc<Mutex<Vec<LinkChange>>> = Arc::default();
    let h = Arc::clone(&heard);
    let r = crate_repo(3, 1, 1);
    let mut s = open_with(
        &r,
        Some(Arc::new(move |c: &LinkChange| {
            h.lock().unwrap().push(c.clone())
        })),
    );
    heard.lock().unwrap().clear();
    put(
        &r.root,
        "src/util.rs",
        "pub fn assist() -> u32 {\n    1\n}\n\npub fn other() -> u32 {\n    2\n}\n",
    );
    step(&mut s, &r, changed(&["src/util.rs"]), "rename");
    let heard = heard.lock().unwrap();
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0].stats, s.last_link_stats());
    let files: BTreeSet<NodeId> = heard[0].files.iter().copied().collect();
    for p in ["src/util.rs", "src/u0.rs", "src/u2.rs", "src/w0.rs"] {
        assert!(files.contains(&file_id(&s, p)), "{p}");
    }
    assert!(!files.contains(&file_id(&s, "src/p0.rs")));
    assert!(heard[0].files.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn a_manifest_edit_relinks_in_the_background() {
    let r = crate_repo(3, 0, 1);
    let mut s = open(&r);
    put(&r.root, "Cargo.toml", "[package]\nname = \"renamed\"\n");
    step(&mut s, &r, changed(&["Cargo.toml"]), "manifest");
    // The update queued a relink, which the background pass did.
    assert!(s.last_link_stats().full);
    let bg = s.last_background_link_stats();
    assert!(bg.background && bg.reloaded && bg.pending == 0, "{bg:?}");
    put(
        &r.root,
        "src/extra/mod.rs",
        "pub fn e() -> u32 { crate::util::helper() }\n",
    );
    step(&mut s, &r, changed(&["src/extra/mod.rs"]), "new folder");
}

#[test]
fn links_off_writes_no_links_and_keeps_no_edges_in_memory() {
    let r = crate_repo(2, 0, 0);
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(r.cache.clone()),
        watch: false,
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_links();
    put(&r.root, "src/util.rs", "pub fn assist() {}\n");
    s.apply_batch(changed(&["src/util.rs"])).unwrap();
    assert!(named_by_links(&s).is_empty());
    assert!(edges_of(&s.graph().read().unwrap()).is_empty());
    assert_eq!(s.last_link_stats(), Default::default());
}

/// Referrers by edge, when imports change: a re-export points elsewhere.
#[test]
fn an_import_change_re_resolves_files_that_import_through_it() {
    let r = crate_repo(0, 0, 0);
    put(
        &r.root,
        "src/lib.rs",
        "pub mod util;\npub mod re;\npub mod a;\npub mod b;\n",
    );
    put(&r.root, "src/re.rs", "pub use crate::util::helper;\n");
    put(
        &r.root,
        "src/a.rs",
        "use crate::re::helper;\n\npub fn fa() -> u32 {\n    helper()\n}\n",
    );
    put(&r.root, "src/b.rs", "pub fn fb() -> u32 {\n    3\n}\n");
    let mut s = open(&r);
    put(
        &r.root,
        "src/re.rs",
        "pub use crate::util::other as helper;\n",
    );
    step(&mut s, &r, changed(&["src/re.rs"]), "re-export changed");
    let st = s.last_link_stats();
    assert!(st.resolved.contains(&file_id(&s, "src/a.rs")), "{st:?}");
    assert!(!st.resolved.contains(&file_id(&s, "src/b.rs")), "{st:?}");
}

/// Referrers by edge, when `Inherit` references change: a base class
/// changes its own base.
#[test]
fn an_inherit_change_re_resolves_subclasses() {
    let r = new_repo();
    put(&r.root, "pyproject.toml", "[project]\nname = \"p\"\n");
    put(
        &r.root,
        "base.py",
        "class Base:\n    def go(self):\n        pass\n\nclass Other:\n    def go(self):\n        pass\n",
    );
    put(
        &r.root,
        "mid.py",
        "from base import Base\n\nclass Mid(Base):\n    pass\n",
    );
    put(
        &r.root,
        "leaf.py",
        "from mid import Mid\n\nclass Leaf(Mid):\n    def x(self):\n        self.go()\n",
    );
    put(&r.root, "lone.py", "def z():\n    return 1\n");
    let mut s = open(&r);
    put(
        &r.root,
        "mid.py",
        "from base import Other\n\nclass Mid(Other):\n    pass\n",
    );
    step(&mut s, &r, changed(&["mid.py"]), "base changed");
    let st = s.last_link_stats();
    assert!(st.resolved.contains(&file_id(&s, "leaf.py")), "{st:?}");
    assert!(!st.resolved.contains(&file_id(&s, "lone.py")), "{st:?}");
}

/// Referrers by name, when a field's declared type changes (story #305:
/// calls on a field resolve through its type).
#[test]
fn a_field_type_change_re_resolves_calls_through_the_field() {
    let r = crate_repo(0, 0, 0);
    put(
        &r.root,
        "src/lib.rs",
        "pub mod a;\npub mod b;\npub mod x;\npub mod user;\npub mod util;\n",
    );
    put(
        &r.root,
        "src/a.rs",
        "pub struct A;\n\nimpl A {\n    pub fn go(&self) {}\n}\n",
    );
    put(
        &r.root,
        "src/b.rs",
        "pub struct B;\n\nimpl B {\n    pub fn go(&self) {}\n}\n",
    );
    put(
        &r.root,
        "src/x.rs",
        "use crate::a::A;\n\npub struct Holder {\n    pub inner: A,\n}\n",
    );
    put(
        &r.root,
        "src/user.rs",
        "use crate::x::Holder;\n\npub fn run(h: &Holder) {\n    h.inner.go();\n}\n",
    );
    let mut s = open(&r);
    put(
        &r.root,
        "src/x.rs",
        "use crate::b::B;\n\npub struct Holder {\n    pub inner: B,\n}\n",
    );
    step(&mut s, &r, changed(&["src/x.rs"]), "field type changed");
    let st = s.last_link_stats();
    assert!(st.resolved.contains(&file_id(&s, "src/user.rs")), "{st:?}");
}

/// Referrers by name, when a method's declared return type changes (bug
/// #386: the next link of a chain resolves through it); the imports stay
/// the same, and the result equals a cold index.
#[test]
fn a_return_type_change_re_resolves_chained_calls() {
    let r = crate_repo(0, 0, 0);
    put(
        &r.root,
        "src/lib.rs",
        "pub mod a;\npub mod b;\npub mod x;\npub mod user;\npub mod util;\n",
    );
    put(
        &r.root,
        "src/a.rs",
        "pub struct A;\n\nimpl A {\n    pub fn go(&self) {}\n}\n",
    );
    put(
        &r.root,
        "src/b.rs",
        "pub struct B;\n\nimpl B {\n    pub fn go(&self) {}\n}\n",
    );
    put(
        &r.root,
        "src/x.rs",
        "use crate::a::A;\nuse crate::b::B;\n\npub struct Holder;\n\nimpl Holder {\n    pub fn get(&self) -> A {\n        A\n    }\n}\n",
    );
    put(
        &r.root,
        "src/user.rs",
        "use crate::x::Holder;\n\npub fn run(h: &Holder) {\n    h.get().go();\n}\n",
    );
    let mut s = open(&r);
    put(
        &r.root,
        "src/x.rs",
        "use crate::a::A;\nuse crate::b::B;\n\npub struct Holder;\n\nimpl Holder {\n    pub fn get(&self) -> B {\n        B\n    }\n}\n",
    );
    step(&mut s, &r, changed(&["src/x.rs"]), "return type changed");
    let st = s.last_link_stats();
    assert!(st.resolved.contains(&file_id(&s, "src/user.rs")), "{st:?}");
}

/// Referrers by path: a module moves, and files importing it by its old or
/// new name are re-resolved.
#[test]
fn a_move_re_resolves_files_that_name_either_path() {
    let r = new_repo();
    put(&r.root, "pyproject.toml", "[project]\nname = \"p\"\n");
    put(&r.root, "shapes.py", "def area():\n    return 1\n");
    put(
        &r.root,
        "old_user.py",
        "import shapes\n\ndef f():\n    return shapes.area()\n",
    );
    put(
        &r.root,
        "new_user.py",
        "import forms\n\ndef g():\n    return forms.area()\n",
    );
    put(&r.root, "lone.py", "def z():\n    return 1\n");
    let mut s = open(&r);
    let id = file_id(&s, "shapes.py");
    std::fs::rename(r.root.join("shapes.py"), r.root.join("forms.py")).unwrap();
    step(
        &mut s,
        &r,
        ChangeBatch {
            changed: vec![rp("forms.py")],
            removed: vec![rp("shapes.py")],
            ..ChangeBatch::default()
        },
        "move",
    );
    assert_eq!(file_id(&s, "forms.py"), id);
    let st = s.last_link_stats();
    for p in ["old_user.py", "new_user.py"] {
        assert!(st.resolved.contains(&file_id(&s, p)), "{p}: {st:?}");
    }
    assert!(!st.resolved.contains(&file_id(&s, "lone.py")), "{st:?}");
}

/// Referrers by path: adding a file another file already imports.
#[test]
fn an_added_file_re_resolves_files_that_imported_it_in_vain() {
    let r = new_repo();
    put(&r.root, "pyproject.toml", "[project]\nname = \"p\"\n");
    put(
        &r.root,
        "user.py",
        "import later\n\ndef f():\n    return later.thing()\n",
    );
    put(&r.root, "lone.py", "def z():\n    return 1\n");
    let mut s = open(&r);
    put(&r.root, "later.py", "def thing():\n    return 2\n");
    step(&mut s, &r, changed(&["later.py"]), "add");
    let st = s.last_link_stats();
    assert!(st.resolved.contains(&file_id(&s, "user.py")), "{st:?}");
    assert!(!st.resolved.contains(&file_id(&s, "lone.py")), "{st:?}");
}

// Timing (story #306): run with
// `cargo test --release -p atlas-index --test links_update -- --ignored --nocapture`.

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i]
}

/// `files` Rust files in 100 modules of a crate. Each file defines four
/// functions and a struct, imports two functions from files in other
/// modules and calls them; file 0 of module 0 also defines `wide`, which
/// `wide_users` files call.
fn synthetic_repo(files: usize, wide_users: usize) -> Repo {
    let r = new_repo();
    let mods = 100.min(files.max(1));
    put(&r.root, "Cargo.toml", "[package]\nname = \"synth\"\n");
    let mut lib = String::new();
    let mut mod_files: Vec<String> = vec![String::new(); mods];
    for i in 0..files {
        let m = i % mods;
        mod_files[m].push_str(&format!("pub mod f{i};\n"));
        let a = (i * 7 + 13) % files;
        let b = (i * 31 + 101) % files;
        let mut body = format!(
            "use crate::m{}::f{a}::fa{a};\nuse crate::m{}::f{b}::fb{b};\n\n",
            a % mods,
            b % mods
        );
        if i < wide_users && i != 0 {
            body.push_str("use crate::m0::f0::wide;\n");
        }
        for (k, name) in ["fa", "fb", "fc", "fd"].iter().enumerate() {
            body.push_str(&format!(
                "pub fn {name}{i}(x: u32) -> u32 {{\n    let y = x + {k};\n    y * 2\n}}\n\n"
            ));
        }
        body.push_str(&format!(
            "pub struct S{i} {{\n    pub v: u32,\n}}\n\npub fn run{i}() -> u32 {{\n    fa{a}(1) + fb{b}(2){}\n}}\n",
            if i < wide_users && i != 0 { " + wide()" } else { "" }
        ));
        if i == 0 {
            body.push_str("\npub fn wide() -> u32 {\n    7\n}\n");
        }
        put(&r.root, &format!("src/m{m}/f{i}.rs"), &body);
    }
    for (m, text) in mod_files.iter().enumerate() {
        lib.push_str(&format!("pub mod m{m};\n"));
        put(&r.root, &format!("src/m{m}/mod.rs"), text);
    }
    put(&r.root, "src/lib.rs", &lib);
    r
}

/// [`big_file`] with a structural change for save `k` (story #416): a
/// function renamed (`big0` to `big0_k`), one added, and every other save
/// one more `use`.
fn big_file_structural(k: usize) -> String {
    let mut s = big_file(k, false).replacen("pub fn big0(", &format!("pub fn big0_{k}("), 1);
    if k % 2 == 1 {
        s = format!("use crate::m0::f0::fa0;\n{s}");
    }
    s.push_str(&format!("\npub fn added{k}() -> u32 {{\n    wide()\n}}\n"));
    s
}

/// A 300-line file body for save `k`: same functions, bodies vary. With
/// `shift`, each body has one to three more lines, so the functions after
/// it move (story #410).
fn big_file(k: usize, shift: bool) -> String {
    let mut s = String::from("use crate::m0::f0::wide;\n\n");
    for f in 0..30 {
        s.push_str(&format!("pub fn big{f}(x: u32) -> u32 {{\n"));
        let extra = if shift { 1 + (k + f) % 3 } else { 0 };
        for l in 0..8 + extra {
            s.push_str(&format!("    let v{l} = x + {};\n", f + l + k));
        }
        s.push_str("    wide()\n}\n");
    }
    s
}

/// Adds, renames and deletes measured per size (story #418).
const SET_CHANGES: usize = 10;

fn measure(files: usize) {
    let wide_users = 1_000.min(files / 2);
    let r = synthetic_repo(files, wide_users);
    put(&r.root, "src/m1/big.rs", &big_file(0, false));
    let mut m1 = std::fs::read_to_string(r.root.join("src/m1/mod.rs")).unwrap();
    m1.push_str("pub mod big;\n");
    put(&r.root, "src/m1/mod.rs", &m1);
    let t = Instant::now();
    let opts = SessionOptions {
        threads: 0,
        cache_root: Some(r.cache.clone()),
        watch: false,
        links: true,
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    let opened = t.elapsed().as_secs_f64();
    s.wait_for_links();
    let relinked = t.elapsed().as_secs_f64();
    let open_stats = s.last_background_link_stats();
    eprintln!(
        "{files} files: open {opened:.1} s, open + full background relink {relinked:.1} s; held state {:.1} MB",
        open_stats.state_bytes as f64 / 1e6
    );

    for shift in [false, true] {
        let mut link = Vec::new();
        let mut whole = Vec::new();
        let mut update = Vec::new();
        let mut prepare = Vec::new();
        let mut plan = Vec::new();
        let mut resolve = Vec::new();
        let mut write = Vec::new();
        let (mut rebuilt, mut checked) = (0, 0);
        let mut state = 0;
        for k in 1..=200 {
            put(&r.root, "src/m1/big.rs", &big_file(k, shift));
            let t = Instant::now();
            s.apply_batch(changed(&["src/m1/big.rs"])).unwrap();
            whole.push(t.elapsed().as_secs_f64() * 1e3);
            let st = s.last_link_stats();
            assert_eq!(st.resolved.len(), 1, "{st:?}");
            link.push(st.ms);
            prepare.push(st.prepare_ms);
            plan.push(st.plan_ms);
            resolve.push(st.resolve_ms);
            write.push(st.write_ms);
            rebuilt += usize::from(st.rebuilt);
            checked += st.checked;
            update.push(s.last_stats().ms);
            state = st.state_bytes;
        }
        for v in [
            &mut link,
            &mut whole,
            &mut update,
            &mut prepare,
            &mut plan,
            &mut resolve,
            &mut write,
        ] {
            v.sort_by(f64::total_cmp);
        }
        eprintln!(
            "{files} files, 200 saves of a 300-line file{}: link part median {:.1} ms p95 {:.1} ms \
             (plan {:.1}, symbol table and resolvers built {:.1}, resolve {:.1}, write {:.1}; \
             state built in {rebuilt} of 200 saves, {checked} resolves checked); update with links \
             median {:.1} ms p95 {:.1} ms; apply_batch median {:.1} ms p95 {:.1} ms; resolver \
             state {:.1} MB",
            if shift { ", lines moved" } else { "" },
            percentile(&link, 0.5),
            percentile(&link, 0.95),
            percentile(&plan, 0.5),
            percentile(&prepare, 0.5),
            percentile(&resolve, 0.5),
            percentile(&write, 0.5),
            percentile(&update, 0.5),
            percentile(&update, 0.95),
            percentile(&whole, 0.5),
            percentile(&whole, 0.95),
            state as f64 / 1e6
        );
    }
    // Structural saves (story #416): symbols renamed and added, a `use`
    // added and removed.
    {
        let mut link = Vec::new();
        let mut whole = Vec::new();
        let mut prepare = Vec::new();
        let mut resolve = Vec::new();
        let (mut rebuilt, mut patched, mut states_rebuilt) = (0, 0, 0);
        let mut state = 0;
        for k in 1..=100 {
            put(&r.root, "src/m1/big.rs", &big_file_structural(k));
            let t = Instant::now();
            s.apply_batch(changed(&["src/m1/big.rs"])).unwrap();
            whole.push(t.elapsed().as_secs_f64() * 1e3);
            let st = s.last_link_stats();
            link.push(st.ms);
            prepare.push(st.prepare_ms);
            resolve.push(st.resolve_ms);
            rebuilt += usize::from(st.rebuilt);
            patched += usize::from(st.patched > 0);
            states_rebuilt += st.states_rebuilt;
            state = st.state_bytes;
        }
        for v in [&mut link, &mut whole, &mut prepare, &mut resolve] {
            v.sort_by(f64::total_cmp);
        }
        eprintln!(
            "{files} files, 100 structural saves of a 300-line file (a function renamed and one \
             added, a `use` added or removed): link part median {:.1} ms p95 {:.1} ms (state \
             patched {:.1}, resolve {:.1}; patched in {patched}, built again in {rebuilt} of 100, \
             language states built again {states_rebuilt}); apply_batch median {:.1} ms p95 \
             {:.1} ms; resolver state {:.1} MB",
            percentile(&link, 0.5),
            percentile(&link, 0.95),
            percentile(&prepare, 0.5),
            percentile(&resolve, 0.5),
            percentile(&whole, 0.5),
            percentile(&whole, 0.95),
            state as f64 / 1e6
        );
    }
    // Files added, deleted and renamed with their `mod` lines (stories
    // #416 and #418): the file list changes.
    {
        let mut m1 = std::fs::read_to_string(r.root.join("src/m1/mod.rs")).unwrap();
        let mut set_changes =
            |what: &str, edit: &mut dyn FnMut(usize, &mut String) -> ChangeBatch| {
                let (mut link, mut whole, mut prep) = (Vec::new(), Vec::new(), Vec::new());
                let (mut plan, mut res) = (Vec::new(), Vec::new());
                let (mut rebuilt, mut full, mut states, mut refs) = (0, 0, 0, 0);
                for k in 0..SET_CHANGES {
                    let b = edit(k, &mut m1);
                    put(&r.root, "src/m1/mod.rs", &m1);
                    let t = Instant::now();
                    s.apply_batch(b).unwrap();
                    whole.push(t.elapsed().as_secs_f64() * 1e3);
                    let st = s.last_link_stats();
                    link.push(st.ms);
                    prep.push(st.prepare_ms);
                    plan.push(st.plan_ms);
                    res.push(st.resolve_ms);
                    refs += st.resolved.len();
                    states += st.states_rebuilt;
                    rebuilt += usize::from(st.rebuilt);
                    full += usize::from(st.full);
                    s.wait_for_links();
                }
                for v in [&mut link, &mut whole, &mut prep, &mut plan, &mut res] {
                    v.sort_by(f64::total_cmp);
                }
                eprintln!(
                    "{files} files, {SET_CHANGES} {what}: link part median {:.1} ms max {:.1} ms \
                 (plan {:.1}, state built or patched {:.1}, resolve {:.1} median; {refs} files \
                 resolved; built again {rebuilt}, language states built again {states}, full \
                 relink {full}); apply_batch median {:.1} ms max {:.1} ms",
                    percentile(&link, 0.5),
                    link[link.len() - 1],
                    percentile(&plan, 0.5),
                    percentile(&prep, 0.5),
                    percentile(&res, 0.5),
                    percentile(&whole, 0.5),
                    whole[whole.len() - 1],
                );
            };
        set_changes("files added with their `mod` lines", &mut |k, m1| {
            put(
                &r.root,
                &format!("src/m1/added{k}.rs"),
                "use crate::m0::f0::wide;\n\npub fn fresh() -> u32 {\n    wide()\n}\n",
            );
            m1.push_str(&format!("pub mod added{k};\n"));
            changed(&[&format!("src/m1/added{k}.rs"), "src/m1/mod.rs"])
        });
        set_changes("files renamed with their `mod` lines", &mut |k, m1| {
            let (from, to) = (format!("added{k}"), format!("moved{k}"));
            std::fs::rename(
                r.root.join(format!("src/m1/{from}.rs")),
                r.root.join(format!("src/m1/{to}.rs")),
            )
            .unwrap();
            *m1 = m1.replace(&format!("pub mod {from};\n"), &format!("pub mod {to};\n"));
            let mut b = changed(&[&format!("src/m1/{to}.rs"), "src/m1/mod.rs"]);
            b.removed.push(rp(&format!("src/m1/{from}.rs")));
            b
        });
        set_changes("files deleted with their `mod` lines", &mut |k, m1| {
            let name = format!("moved{k}");
            std::fs::remove_file(r.root.join(format!("src/m1/{name}.rs"))).unwrap();
            *m1 = m1.replace(&format!("pub mod {name};\n"), "");
            let mut b = changed(&["src/m1/mod.rs"]);
            b.removed.push(rp(&format!("src/m1/{name}.rs")));
            b
        });
    }
    if let Some(mb) = peak_rss_mb() {
        eprintln!("{files} files: peak resident memory of the test process {mb:.0} MB");
    }

    // Rename `wide`, used by `wide_users` files.
    let f0 = std::fs::read_to_string(r.root.join("src/m0/f0.rs")).unwrap();
    put(
        &r.root,
        "src/m0/f0.rs",
        &f0.replace("pub fn wide()", "pub fn wide2()"),
    );
    let t = Instant::now();
    s.apply_batch(changed(&["src/m0/f0.rs"])).unwrap();
    let now = t.elapsed().as_secs_f64() * 1e3;
    let st = s.last_link_stats();
    s.wait_for_links();
    let all = t.elapsed().as_secs_f64() * 1e3;
    eprintln!(
        "{files} files, rename of a function used by {} files: save {now:.0} ms \
         (link part {:.0} ms, state built {}, files patched {}, {} re-resolved, {} deferred, {} \
         dead edges dropped); background pass done after {all:.0} ms",
        wide_users - 1,
        st.ms,
        st.rebuilt,
        st.patched,
        st.resolved.len(),
        st.deferred,
        st.killed
    );
}

#[test]
#[ignore]
fn measure_link_updates() {
    let sizes: Vec<usize> = std::env::var("ATLAS_LINK_FILES")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![10_000, 100_000]);
    for n in sizes {
        measure(n);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=a", "-c", "user.email=a@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// A 1,000-file branch switch with links, on a `files`-file synthetic crate:
/// 600 files modified, 200 added and 200 deleted.
#[test]
#[ignore]
fn measure_branch_switch_with_links() {
    if Command::new("git").arg("--version").output().is_err() {
        eprintln!("git not found; skipped");
        return;
    }
    let files: usize = std::env::var("ATLAS_LINK_FILES")
        .ok()
        .and_then(|v| v.split(',').next().and_then(|x| x.trim().parse().ok()))
        .unwrap_or(10_000);
    let r = synthetic_repo(files, 0);
    git(&r.root, &["init", "-q", "-b", "main"]);
    git(&r.root, &["add", "-A"]);
    git(&r.root, &["commit", "-q", "-m", "main"]);
    git(&r.root, &["checkout", "-q", "-b", "other"]);
    let mods = 100;
    for i in 1..601 {
        let p = format!("src/m{}/f{i}.rs", i % mods);
        let body = std::fs::read_to_string(r.root.join(&p)).unwrap();
        put(&r.root, &p, &body.replace("pub fn fd", "pub fn fe"));
    }
    for i in files - 200..files {
        std::fs::remove_file(r.root.join(format!("src/m{}/f{i}.rs", i % mods))).unwrap();
    }
    for i in 0..200 {
        put(
            &r.root,
            &format!("src/m{}/n{i}.rs", i % mods),
            &format!("pub fn n{i}() -> u32 {{\n    crate::m0::f0::fa0(1)\n}}\n"),
        );
    }
    git(&r.root, &["add", "-A"]);
    git(&r.root, &["commit", "-q", "-m", "other"]);
    git(&r.root, &["checkout", "-q", "main"]);
    let opts = SessionOptions {
        threads: 0,
        cache_root: Some(r.cache.clone()),
        watch: false,
        links: true,
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_history();
    s.wait_for_links();
    let from = git(&r.root, &["rev-parse", "HEAD"]);
    git(&r.root, &["checkout", "-q", "other"]);
    let names = git(
        &r.root,
        &["diff", "--name-only", "--no-renames", from.trim(), "HEAD"],
    );
    let mut b = ChangeBatch {
        git_changed: true,
        ..ChangeBatch::default()
    };
    for n in names.lines() {
        if r.root.join(n).exists() {
            b.changed.push(rp(n));
        } else {
            b.removed.push(rp(n));
        }
    }
    b.changed.sort();
    b.removed.sort();
    assert_eq!(b.changed.len() + b.removed.len(), 1_000);
    let t = Instant::now();
    s.apply_batch(b).unwrap();
    let now = t.elapsed().as_secs_f64() * 1e3;
    let st = s.last_link_stats();
    s.wait_for_links();
    let all = t.elapsed().as_secs_f64() * 1e3;
    eprintln!(
        "{files} files, 1,000-file branch switch with links: update {now:.0} ms (update part {:.0} ms, \
         link part {:.0} ms, full relink queued: {}, {} re-resolved, {} deferred); \
         links complete after {all:.0} ms",
        s.last_stats().ms,
        st.ms,
        st.full,
        st.resolved.len(),
        st.deferred
    );
}

/// Peak resident memory of this process, in MB (Linux; `None` elsewhere).
fn peak_rss_mb() -> Option<f64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

/// Open a test repository with links: first open (cold index and the full
/// background relink), then a reopen (the background pass again, which a
/// freshness marker would skip), then a body-only save of one file.
/// Needs `ATLAS_TEST_REPOS` with the named repositories fetched
/// (`ATLAS_LINK_REPOS`, default `tokio,django`); run one repository per
/// process to read its peak memory.
#[test]
#[ignore]
fn measure_open_on_test_repositories() {
    let Ok(dir) = std::env::var("ATLAS_TEST_REPOS") else {
        eprintln!("ATLAS_TEST_REPOS not set; skipped");
        return;
    };
    let names = std::env::var("ATLAS_LINK_REPOS").unwrap_or_else(|_| "tokio,django".into());
    for name in names.split(',') {
        let src = Path::new(&dir).join(name);
        if !src.is_dir() {
            eprintln!("{name}: not fetched; skipped");
            continue;
        }
        let r = new_repo();
        let status = Command::new("cp")
            .arg("-a")
            .arg(format!("{}/.", src.display()))
            .arg(&r.root)
            .status()
            .unwrap();
        assert!(status.success());
        let opts = SessionOptions {
            threads: 0,
            cache_root: Some(r.cache.clone()),
            watch: false,
            links: true,
            ..SessionOptions::new(&r.root)
        };
        for round in ["first open", "reopen"] {
            let t = Instant::now();
            let s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
            let opened = t.elapsed().as_secs_f64();
            s.wait_for_links();
            let done = t.elapsed().as_secs_f64();
            let bg = s.last_background_link_stats();
            eprintln!(
                "{name} {round}: open returned after {opened:.2} s, links complete after {done:.2} s \
                 (background pass {:.2} s: inputs read in {:.2} s, {} files re-resolved, {} written); \
                 resolver state {:.1} MB; peak RSS {:.0} MB",
                done - opened,
                bg.plan_ms / 1e3,
                bg.resolved.len(),
                bg.files_written,
                bg.state_bytes as f64 / 1e6,
                peak_rss_mb().unwrap_or(f64::NAN)
            );
            if round == "reopen" {
                let mut s = s;
                let pick = s
                    .with_store(|st| {
                        let mut best: Option<(String, usize)> = None;
                        st.for_each_node(&[NodeKind::File], |n| {
                            let p = n.path.display().to_string();
                            if (p.ends_with(".rs") || p.ends_with(".py"))
                                && best.as_ref().is_none_or(|b| p < b.0)
                            {
                                best = Some((p, 0));
                            }
                        })
                        .unwrap();
                        best.unwrap().0
                    })
                    .unwrap();
                let body = std::fs::read_to_string(r.root.join(&pick)).unwrap();
                let mut times = Vec::new();
                for k in 0..20 {
                    let comment = if pick.ends_with(".py") { "#" } else { "//" };
                    put(&r.root, &pick, &format!("{body}\n{comment} edit {k}\n"));
                    s.apply_batch(changed(&[pick.as_str()])).unwrap();
                    times.push(s.last_link_stats().ms);
                }
                times.sort_by(f64::total_cmp);
                let st = s.last_link_stats();
                eprintln!(
                    "{name}: 20 body-only saves of {pick}: link part median {:.1} ms max {:.1} ms \
                     (table and resolvers {:.1} ms, {} re-resolved)",
                    percentile(&times, 0.5),
                    percentile(&times, 1.0),
                    st.prepare_ms,
                    st.resolved.len()
                );
            }
        }
    }
}

/// A dump with every node id replaced by the node's kind, path, name and
/// lines, aliases dropped and lines sorted: equal for two indexes of one tree
/// that differ only in which ids their nodes carry.
fn without_ids(dump: &str) -> String {
    let is_id = |w: &str| w.len() == 16 && w.bytes().all(|b| b.is_ascii_hexdigit());
    let mut key = std::collections::HashMap::new();
    for l in dump.lines().filter(|l| l.starts_with("node ")) {
        let id = l.split(' ').nth(1).unwrap();
        let kind = l.split(' ').nth(2).unwrap();
        let field = |f: &str| {
            l.find(f)
                .map(|i| l[i..].split(" parent=").next().unwrap_or("").to_string())
                .unwrap_or_default()
        };
        let lines = l
            .find(" lines=")
            .map(|i| l[i..].split(' ').nth(1).unwrap_or(""))
            .unwrap_or("");
        key.insert(
            id.to_string(),
            format!(
                "{kind}|{}|{lines}",
                field("path=").split(" name=").collect::<Vec<_>>().join("|")
            ),
        );
    }
    let mut out: Vec<String> = Vec::new();
    for l in dump.lines().filter(|l| !l.starts_with("alias ")).map(|l| {
        let padded;
        let l = if l.starts_with("ref_name ") {
            // `{:x}` of an i64 drops leading zeros.
            let (head, id) = l.rsplit_once(' ').unwrap();
            padded = format!("{head} {id:0>16}");
            padded.as_str()
        } else {
            l
        };
        l.split(' ')
            .map(|w| {
                let w2 = w.trim_start_matches("parent=").trim_start_matches("file=");
                match key.get(w2) {
                    Some(k) if is_id(w2) => {
                        format!("{}{{{k}}}", &w[..w.len() - w2.len()])
                    }
                    _ => w.to_string(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    }) {
        // A node's metrics belong on its line, so sorting keeps them there.
        // A renamed file keeps its first-commit time; a cold run has none
        // for the new path.
        let l = match l.find(" FirstCommitTime=") {
            Some(i) => {
                let rest = &l[i + 1..];
                let end = rest.find(' ').map_or(l.len(), |e| i + 1 + e);
                format!("{}{}", &l[..i], &l[end..])
            }
            None => l,
        };
        match out.last_mut() {
            Some(prev) if l.starts_with("  metrics ") => {
                prev.push_str(&l);
            }
            _ => out.push(l),
        }
    }
    out.sort();
    out.join("\n") + "\n"
}

/// Small deterministic generator for the seeded edits below.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Source files of the copy (Rust, Python, TypeScript, JavaScript), as
/// repository-relative paths with `/`, sorted; `.git` and `node_modules`
/// are skipped. Files over 200 KB are left alone.
fn edit_candidates(root: &Path) -> Vec<String> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if name != ".git" && name != "node_modules" {
                    walk(&p, root, out);
                }
            } else if ["rs", "py", "ts", "tsx", "js"]
                .iter()
                .any(|x| name.ends_with(&format!(".{x}")))
                && e.metadata().is_ok_and(|m| m.len() < 200_000)
            {
                let rel = p.strip_prefix(root).unwrap();
                out.push(
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn ext_of(p: &str) -> &str {
    p.rsplit('.').next().unwrap_or("")
}

/// One seeded batch of one to three edits on the copy: splice lines of a
/// same-language file onto a file, cut a file to its first half, delete,
/// add (a copy of another file under a new name) or rename. `files` is kept
/// current.
fn seeded_batch(rng: &mut Lcg, root: &Path, files: &mut Vec<String>, k: &mut usize) -> ChangeBatch {
    let mut b = ChangeBatch::default();
    for _ in 0..=rng.below(3) {
        if files.len() < 10 {
            break;
        }
        let f = files[rng.below(files.len())].clone();
        let same: Vec<&String> = files.iter().filter(|g| ext_of(g) == ext_of(&f)).collect();
        let other = same[rng.below(same.len())].clone();
        let body = std::fs::read_to_string(root.join(&f)).unwrap_or_default();
        let donor = std::fs::read_to_string(root.join(&other)).unwrap_or_default();
        *k += 1;
        match rng.below(7) {
            0..=2 => {
                let take: String = donor.lines().take(40).map(|l| format!("{l}\n")).collect();
                put(root, &f, &format!("{body}\n{take}"));
                b.changed.push(rp(&f));
            }
            3 => {
                let n = body.lines().count() / 2;
                let cut: String = body.lines().take(n).map(|l| format!("{l}\n")).collect();
                put(root, &f, &cut);
                b.changed.push(rp(&f));
            }
            4 => {
                std::fs::remove_file(root.join(&f)).unwrap();
                files.retain(|g| *g != f);
                b.removed.push(rp(&f));
            }
            5 => {
                let to = format!("atlas_edit/n{k}.{}", ext_of(&f));
                put(root, &to, &donor);
                files.push(to.clone());
                b.changed.push(rp(&to));
            }
            _ => {
                let dir = f.rsplit_once('/').map_or("", |(d, _)| d);
                let to = format!(
                    "{}{}r{k}.{}",
                    dir,
                    if dir.is_empty() { "" } else { "/" },
                    ext_of(&f)
                );
                std::fs::rename(root.join(&f), root.join(&to)).unwrap();
                files.retain(|g| *g != f);
                files.push(to.clone());
                b.removed.push(rp(&f));
                b.changed.push(rp(&to));
            }
        }
        files.sort();
        files.dedup();
    }
    // The watcher never reports one path as both changed and removed.
    let removed = b.removed.clone();
    b.changed.retain(|p| !removed.contains(p));
    b.changed.sort();
    b.changed.dedup();
    b.removed.sort();
    b.removed.dedup();
    b
}

/// 200 seeded edits through `IndexSession::apply_batch` with links on, on a
/// copy of each test repository (story #317). Every tenth batch is compared
/// with the cold index plus resolve stage run on the store as it was just
/// before (`step`), and the end state is compared with the same on the
/// store as it was before the first edit, so the 200 edits are checked
/// together. Needs `ATLAS_TEST_REPOS` and `ATLAS_EDIT_REPOS` (default
/// `ripgrep,django`); `ATLAS_EDITS` changes the count.
#[test]
#[ignore]
fn seeded_edits_match_the_cold_index_on_test_repositories() {
    run_seeded(0x317_0001, seeded_batch);
}

/// One seeded batch of one to three saves that add a blank line or a
/// comment line at a random place in a file (story #410): most keep every
/// symbol and import and move only lines, so the resolver state is kept.
#[allow(clippy::ptr_arg)] // Same signature as `seeded_batch` ([`BatchFn`]).
fn seeded_line_batch(
    rng: &mut Lcg,
    root: &Path,
    files: &mut Vec<String>,
    _k: &mut usize,
) -> ChangeBatch {
    let mut b = ChangeBatch::default();
    for _ in 0..=rng.below(3) {
        if files.is_empty() {
            break;
        }
        let f = files[rng.below(files.len())].clone();
        let body = std::fs::read_to_string(root.join(&f)).unwrap_or_default();
        let lines: Vec<&str> = body.lines().collect();
        let at = rng.below(lines.len() + 1);
        let comment = if ext_of(&f) == "py" {
            "# edit"
        } else {
            "// edit"
        };
        let add = if rng.below(2) == 0 { "" } else { comment };
        let mut out: Vec<&str> = lines[..at].to_vec();
        out.push(add);
        out.extend(&lines[at..]);
        put(root, &f, &format!("{}\n", out.join("\n")));
        b.changed.push(rp(&f));
    }
    b.changed.sort();
    b.changed.dedup();
    b
}

/// [`seeded_edits_match_the_cold_index_on_test_repositories`] with saves
/// that add a line ([`seeded_line_batch`]): the kept resolver state (story
/// #410) is checked against the cold index the same way, and every resolve
/// on a kept state against a fresh build.
#[test]
#[ignore]
fn seeded_line_edits_match_the_cold_index_on_test_repositories() {
    run_seeded(0x410_0001, seeded_line_batch);
}

type BatchFn = fn(&mut Lcg, &Path, &mut Vec<String>, &mut usize) -> ChangeBatch;

fn run_seeded(seed: u64, batch: BatchFn) {
    let Ok(dir) = std::env::var("ATLAS_TEST_REPOS") else {
        eprintln!("ATLAS_TEST_REPOS not set; skipped");
        return;
    };
    let total: usize = std::env::var("ATLAS_EDITS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    let names = std::env::var("ATLAS_EDIT_REPOS").unwrap_or_else(|_| "ripgrep,django".into());
    for name in names.split(',') {
        let src = Path::new(&dir).join(name);
        if !src.is_dir() {
            eprintln!("{name}: not fetched; skipped");
            continue;
        }
        let r = new_repo();
        let status = Command::new("cp")
            .arg("-a")
            .arg(format!("{}/.", src.display()))
            .arg(&r.root)
            .status()
            .unwrap();
        assert!(status.success());
        let mut s = open(&r);
        let start = snapshot(&s, &r.scratch);
        let mut files = edit_candidates(&r.root);
        let mut rng = Lcg(seed);
        let (mut edits, mut batches, mut k) = (0, 0, 0usize);
        // Story #410: updates that resolved on the kept state, that built
        // it again, and that queued a full relink; resolves checked. Story
        // #416: of the kept, those that patched files in, and language
        // states built again by a patch.
        let (mut kept, mut rebuilt, mut full, mut checked) = (0, 0, 0, 0);
        let (mut patched, mut states_rebuilt) = (0, 0);
        // Story #418: per language, states updated in place and built again
        // by a patch.
        let mut by_lang: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
        while edits < total {
            let b = batch(&mut rng, &r.root, &mut files, &mut k);
            let n = b.changed.len().max(b.removed.len());
            assert!(
                n > 0 || files.len() >= 10,
                "{name}: fewer than 10 editable files; the test needs a larger repository"
            );
            if n == 0 {
                continue;
            }
            edits += n;
            batches += 1;
            let what = format!("{name}: batch {batches} ({edits} edits)");
            if std::env::var_os("ATLAS_EDIT_TRACE").is_some() {
                eprintln!("{what}: changed {:?} removed {:?}", b.changed, b.removed);
            }
            if batches % 10 == 0 {
                step(&mut s, &r, b, &what);
            } else {
                s.apply_batch(b).expect(&what);
            }
            let st = s.last_link_stats();
            checked += st.checked;
            if st.full {
                full += 1;
            } else if st.rebuilt {
                rebuilt += 1;
            } else if !st.resolved.is_empty() {
                kept += 1;
                patched += usize::from(st.patched > 0);
                states_rebuilt += st.states_rebuilt;
                for l in &st.states_updated_langs {
                    by_lang.entry(format!("{l:?}")).or_default().0 += 1;
                }
                for l in &st.states_rebuilt_langs {
                    by_lang.entry(format!("{l:?}")).or_default().1 += 1;
                }
            }
            if batches % 10 != 0 {
                s.wait_for_history();
                s.wait_for_links();
            }
        }
        let mut cold = Store::open(&start).unwrap();
        cold_into(&mut cold, &r.root);
        // Files renamed across batches keep their ids and aliases in the
        // incremental index; a cold run gives them new ones. So the end
        // state is compared by path and name, not by id, and aliases are
        // and first-commit times left out; every step above is compared strictly.
        assert_same(
            &without_ids(&s.with_store(full_dump).unwrap()),
            &without_ids(&full_dump(&cold)),
            &format!(
                "{name}: after {edits} edits in {batches} batches (ids, aliases and first-commit times left out)"
            ),
        );
        assert_edges_match_store(&s, name);
        eprintln!("{name}: {edits} seeded edits in {batches} batches end equal to the cold index");
        eprintln!(
            "{name}: resolver state kept in {kept} updates ({patched} of them patched, \
             {states_rebuilt} language states built again), built again in {rebuilt}, \
             full relink queued in {full}; {checked} resolves checked against a fresh build"
        );
        for (l, (u, b)) in &by_lang {
            eprintln!("{name}: {l} state updated in place {u}, built again {b}");
        }
    }
}

/// Story #422: the session measures again on request, after link writes
/// made the stored measures stale, and the in-memory graph then holds the
/// stored values; a second request with nothing new does nothing.
#[test]
fn measuring_in_the_background_refreshes_the_graph() {
    use atlas_core::MetricKey;
    let measure = |s: &IndexSession| {
        let (tx, rx) = std::sync::mpsc::channel();
        s.measure_in_background(move |r| tx.send(r.map(|o| o.is_some())).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
            .unwrap()
    };
    let graph_matches_store = |s: &IndexSession, what: &str| {
        let g = s.snapshot();
        s.with_store(|st| {
            assert!(atlas_index::measure::is_current(st).unwrap(), "{what}");
            for key in atlas_index::measure::KEYS {
                let stored: std::collections::BTreeMap<NodeId, f64> = st
                    .metrics(key)
                    .unwrap()
                    .into_iter()
                    .filter(|(id, _)| g.ix(*id).is_some_and(|ix| ix & (1 << 31) == 0))
                    .collect();
                let held: std::collections::BTreeMap<NodeId, f64> = g
                    .nodes()
                    .filter_map(|ix| g.metric(key, ix).map(|v| (g.id(ix), v)))
                    .collect();
                assert_eq!(held, stored, "{what}: {key:?}");
            }
        })
        .unwrap();
    };
    let r = crate_repo(3, 1, 1);
    let mut s = open(&r);
    // Opening relinked: the measures are stale until measured.
    assert!(measure(&s), "first measure");
    graph_matches_store(&s, "after open");
    assert!(!measure(&s), "nothing changed since");
    let util = file_id(&s, "src/util.rs");
    let fan_in = |s: &IndexSession| {
        let g = s.snapshot();
        g.metric(MetricKey::FanIn, g.ix(util).unwrap())
    };
    let before = fan_in(&s);
    // `assist` now exists in util.rs: w0 links to it too.
    put(
        &r.root,
        "src/util.rs",
        "pub fn helper() -> u32 {\n    1\n}\n\npub fn assist() -> u32 {\n    2\n}\n",
    );
    step(&mut s, &r, changed(&["src/util.rs"]), "add assist");
    s.wait_for_links();
    assert!(measure(&s), "stale after the save");
    graph_matches_store(&s, "after the save");
    assert!(fan_in(&s) > before, "{before:?} -> {:?}", fan_in(&s));
    s.shutdown();
}

/// Story #422: how long a background measure holds the store, and a body
/// save's time to `Changed` alone and while a measure runs, on the
/// synthetic crate (`ATLAS_LINK_FILES`, first value, default 100,000).
#[test]
#[ignore]
fn measure_lock_and_saves_during_a_measure() {
    let files: usize = std::env::var("ATLAS_LINK_FILES")
        .ok()
        .and_then(|v| v.split(',').next().and_then(|x| x.trim().parse().ok()))
        .unwrap_or(100_000);
    let r = synthetic_repo(files, 0);
    let opts = SessionOptions {
        threads: 0,
        cache_root: Some(r.cache.clone()),
        watch: false,
        links: true,
        ..SessionOptions::new(&r.root)
    };
    let mut s = IndexSession::open(&opts, Box::new(|_| {})).unwrap();
    s.wait_for_history();
    s.wait_for_links();
    let path = "src/m1/f1.rs";
    let body = std::fs::read_to_string(r.root.join(path)).unwrap();
    let mut k = 0u32;
    let mut called = false;
    // `relink` adds or drops a call, so the links change and the measures
    // go stale; otherwise only a body changes (the call stays as it was).
    let mut save = |s: &mut IndexSession, relink: bool| {
        k += 1;
        called ^= relink;
        let mut text = body.replace("y * 2", &format!("y * 2 + {k}"));
        if called {
            text = text.replace("(2)\n}", "(2) + fc1(3)\n}");
        }
        put(&r.root, path, &text);
        let t = Instant::now();
        s.apply_batch(changed(&[path])).unwrap();
        t.elapsed().as_secs_f64() * 1e3
    };
    let measure = |s: &IndexSession| {
        let (tx, rx) = std::sync::mpsc::channel();
        s.measure_in_background(move |r| tx.send(r.map(|o| o.is_some())).unwrap());
        rx
    };
    // The first measure after the open (everything relinked).
    let t = Instant::now();
    assert!(measure(&s).recv().unwrap().unwrap());
    let first = t.elapsed().as_secs_f64() * 1e3;
    let first_lock = s.last_measure_lock_ms();
    let alone: Vec<f64> = (0..20).map(|_| save(&mut s, false)).collect();
    let mut during = Vec::new();
    let mut locks = Vec::new();
    for _ in 0..5 {
        save(&mut s, false);
        save(&mut s, true);
        s.wait_for_links();
        let rx = measure(&s);
        // Let the measure take the store, then save.
        std::thread::sleep(std::time::Duration::from_millis(5));
        during.push(save(&mut s, false));
        assert!(rx.recv().unwrap().unwrap(), "the links changed: measured");
        locks.push(s.last_measure_lock_ms());
    }
    let med = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let max = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    eprintln!(
        "{files} files: first measure {first:.0} ms (store held {first_lock:.0} ms); \
         measure after a link change: store held median {:.1} ms, max {:.1} ms; \
         body save to Changed alone median {:.1} ms, max {:.1} ms; \
         with a measure running median {:.0} ms, max {:.0} ms",
        med(&mut locks.clone()),
        max(&locks),
        med(&mut alone.clone()),
        max(&alone),
        med(&mut during.clone()),
        max(&during),
    );
    s.shutdown();
}

/// Story #458: a file that becomes a test file, or stops being one, makes
/// the measures stale, and the next background measure writes its Tests
/// edges and the counts of the files it reaches (or removes them).
#[test]
fn a_file_turning_into_a_test_file_is_measured_again() {
    use atlas_core::{EdgeKind, MetricKey};
    let measure = |s: &IndexSession| {
        let (tx, rx) = std::sync::mpsc::channel();
        s.measure_in_background(move |r| tx.send(r.map(|o| o.is_some())).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
            .unwrap()
    };
    let r = crate_repo(1, 0, 0);
    let mut s = open(&r);
    measure(&s);
    let (u0, util) = (file_id(&s, "src/u0.rs"), file_id(&s, "src/util.rs"));
    let state = |s: &IndexSession| {
        s.with_store(|st| {
            let current = atlas_index::measure::is_current(st).unwrap();
            let edges: Vec<_> = atlas_index::measure::stored_tests_edges(st)
                .unwrap()
                .into_iter()
                .map(|e| (e.src, e.dst, e.kind))
                .collect();
            let reached = st
                .metrics(MetricKey::TestsReaching)
                .unwrap()
                .into_iter()
                .find(|(n, _)| *n == util)
                .map(|(_, v)| v);
            (current, edges, reached)
        })
        .unwrap()
    };
    assert_eq!(state(&s), (true, vec![], Some(0.0)));
    let plain =
        "use crate::util::helper;\n\npub fn f0() -> u32 {\n    helper()\n}\n\nfn checks() {}\n";
    put(&r.root, "src/u0.rs", plain);
    step(
        &mut s,
        &r,
        changed(&["src/u0.rs"]),
        "a function that is not a test",
    );
    s.wait_for_links();
    measure(&s);
    assert_eq!(state(&s), (true, vec![], Some(0.0)));
    // Only the attribute changes: no link row does.
    put(
        &r.root,
        "src/u0.rs",
        &plain.replace("fn checks", "#[test]\nfn checks"),
    );
    step(
        &mut s,
        &r,
        changed(&["src/u0.rs"]),
        "u0 becomes a test file",
    );
    s.wait_for_links();
    assert!(!state(&s).0, "stale after the edit");
    assert!(measure(&s));
    assert_eq!(
        state(&s),
        (true, vec![(u0, util, EdgeKind::Tests)], Some(1.0))
    );
    assert_edges_match_store(&s, "after the measure");
    // Only the attribute goes again.
    put(&r.root, "src/u0.rs", plain);
    step(&mut s, &r, changed(&["src/u0.rs"]), "u0 is source again");
    s.wait_for_links();
    assert!(!state(&s).0, "stale after the second edit");
    assert!(measure(&s));
    assert_eq!(state(&s), (true, vec![], Some(0.0)));
    assert_edges_match_store(&s, "after the second measure");
    s.shutdown();
}

/// Issue #479: adding or removing an inline `#[cfg(test)]` module makes the
/// measures stale, also when only the attribute changes and no link row
/// does, and the next measure counts the file as a test origin (or no
/// longer).
#[test]
fn inline_tests_added_and_removed_are_measured_again() {
    use atlas_core::{EdgeKind, MetricKey};
    let measure = |s: &IndexSession| {
        let (tx, rx) = std::sync::mpsc::channel();
        s.measure_in_background(move |r| tx.send(r.map(|o| o.is_some())).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
            .unwrap()
    };
    let r = crate_repo(1, 0, 0);
    let mut s = open(&r);
    measure(&s);
    let (u0, util) = (file_id(&s, "src/u0.rs"), file_id(&s, "src/util.rs"));
    let state = |s: &IndexSession| {
        s.with_store(|st| {
            let current = atlas_index::measure::is_current(st).unwrap();
            let edges: Vec<_> = atlas_index::measure::stored_tests_edges(st)
                .unwrap()
                .into_iter()
                .map(|e| (e.src, e.dst, e.kind))
                .collect();
            let reached = |f: NodeId| {
                st.metrics(MetricKey::TestsReaching)
                    .unwrap()
                    .into_iter()
                    .find(|(n, _)| *n == f)
                    .map(|(_, v)| v)
            };
            (current, edges, reached(u0), reached(util))
        })
        .unwrap()
    };
    assert_eq!(state(&s), (true, vec![], Some(0.0), Some(0.0)));
    let plain = "use crate::util::helper;\n\npub fn f0() -> u32 {\n    helper()\n}\n";
    // No `#[test]` inside: without the attribute the module is plain code
    // and the file no test file.
    let module = "\nmod tests {\n    pub fn t() {\n        \
                  let _ = crate::util::helper();\n    }\n}\n";
    let inline = format!("{plain}\n#[cfg(test)]{module}");
    put(&r.root, "src/u0.rs", &inline);
    step(&mut s, &r, changed(&["src/u0.rs"]), "inline tests added");
    s.wait_for_links();
    assert!(!state(&s).0, "stale after the edit");
    assert!(measure(&s));
    let tested = (
        true,
        vec![(u0, util, EdgeKind::Tests)],
        Some(1.0),
        Some(1.0),
    );
    assert_eq!(state(&s), tested);
    assert_edges_match_store(&s, "after the measure");
    // Only the attribute goes: the module is plain code, no link row
    // changes.
    put(&r.root, "src/u0.rs", &format!("{plain}\n{module}"));
    step(&mut s, &r, changed(&["src/u0.rs"]), "the attribute removed");
    s.wait_for_links();
    assert!(!state(&s).0, "stale after the attribute went");
    assert!(measure(&s));
    assert_eq!(state(&s), (true, vec![], Some(0.0), Some(0.0)));
    // And back.
    put(&r.root, "src/u0.rs", &inline);
    step(&mut s, &r, changed(&["src/u0.rs"]), "the attribute back");
    s.wait_for_links();
    assert!(!state(&s).0, "stale after the attribute came back");
    assert!(measure(&s));
    assert_eq!(state(&s), tested);
    // The module removed.
    put(&r.root, "src/u0.rs", plain);
    step(&mut s, &r, changed(&["src/u0.rs"]), "inline tests removed");
    s.wait_for_links();
    assert!(!state(&s).0, "stale after the module went");
    assert!(measure(&s));
    assert_eq!(state(&s), (true, vec![], Some(0.0), Some(0.0)));
    assert_edges_match_store(&s, "after the last measure");
    s.shutdown();
}

/// Bug #496: which definitions a file sees by name depends on the crate a
/// module is in. Moving `mod helpers;` from the library to the binary
/// takes `helpers.rs` out of what the integration test sees, and back.
#[test]
fn moving_a_mod_between_crates_re_resolves_who_sees_it() {
    let r = new_repo();
    put(&r.root, "Cargo.toml", "[package]\nname = \"demo\"\n");
    put(&r.root, "src/lib.rs", "mod helpers;\n");
    put(&r.root, "src/main.rs", "fn main() {}\n");
    put(&r.root, "src/helpers.rs", "pub fn unique_helper() {}\n");
    put(
        &r.root,
        "tests/it.rs",
        "#[test]\nfn t() {\n    unique_helper();\n}\n",
    );
    let mut s = open(&r);
    put(&r.root, "src/lib.rs", "\n");
    put(&r.root, "src/main.rs", "mod helpers;\n\nfn main() {}\n");
    step(
        &mut s,
        &r,
        changed(&["src/lib.rs", "src/main.rs"]),
        "mod moved to the binary",
    );
    put(&r.root, "src/lib.rs", "mod helpers;\n");
    put(&r.root, "src/main.rs", "fn main() {}\n");
    step(
        &mut s,
        &r,
        changed(&["src/lib.rs", "src/main.rs"]),
        "mod moved back to the library",
    );
}
