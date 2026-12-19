//! The full-text index through the pipeline (story #315): filled by the
//! cold index, kept current by saves, queried with phrases checked against
//! the files.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_core::{NodeId, RepoPath};
use atlas_graph::schema::meta_key;
use atlas_graph::session::Session;
use atlas_graph::text::{Columns, TextQuery};
use atlas_graph::{Store, TextHit};
use atlas_index::{IndexOptions, IndexSession, SessionOptions, index_cold, text};
use atlas_walk::ChangeBatch;

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

const LIB: &str = "\
/// Opens the store.
pub fn openStore(path: &str) -> Store {
    // the cache folder is created here
    let m = \"unable to reach the server\";
    Store::create(path)
}

pub struct ConnectionPool {
    size: u32,
}

pub fn database_handle() -> u32 {
    // query set filter for later
    7
}
";

const PY: &str = "\
class QuerySet:
    \"\"\"A lazy database lookup.\"\"\"

    def filter(self, rows):
        # keep the matching rows
        return [r for r in rows if r]


def reach():
    return \"query set\"
";

fn fixture(root: &Path) {
    put(
        root,
        "core/Cargo.toml",
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
    );
    put(root, "core/src/lib.rs", LIB);
    put(
        root,
        "tools/pyproject.toml",
        "[project]\nname = \"tools\"\n",
    );
    put(root, "tools/query.py", PY);
    put(
        root,
        "web/app.ts",
        "// Fetch the user list.\nexport function loadUsers(): string { return \"/api/users\"; }\n",
    );
    put(
        root,
        "kernel/slab.c",
        "/* slab allocator */\nint kmalloc_pages(int n) { return n; }\n",
    );
    put(root, "README.md", "# a database tool\n");
}

fn tmp_repo() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    (tmp, root)
}

fn cold(root: &Path, store: &mut Store, threads: usize, on: bool) -> atlas_index::IndexSummary {
    let opts = IndexOptions {
        threads,
        text: on,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, store, &|_| {}, &AtomicBool::new(false)).expect("index")
}

fn fresh(root: &Path, threads: usize) -> Store {
    let mut s = Store::in_memory().unwrap();
    cold(root, &mut s, threads, true);
    s
}

fn hits(store: &Store, root: &Path, q: &str) -> Vec<TextHit> {
    text::search(store, root, &TextQuery::new(q, 50)).unwrap()
}

/// (qualified name or path, lines) per hit, in order.
fn named(store: &Store, root: &Path, q: &str) -> Vec<(String, Vec<u32>)> {
    hits(store, root, q)
        .into_iter()
        .map(|h| {
            let n = store.node(h.node).unwrap().unwrap();
            let name = if n.file.is_some_and(|f| f != n.id) {
                n.name
            } else {
                String::from_utf8_lossy(n.path.as_bytes()).into_owned()
            };
            (name, h.lines)
        })
        .collect()
}

fn first(store: &Store, root: &Path, q: &str) -> String {
    named(store, root, q)
        .into_iter()
        .next()
        .map(|x| x.0)
        .unwrap_or_default()
}

const QUERIES: &[&str] = &[
    "database",
    "store",
    "cache folder",
    "server",
    "query set",
    "\"query set\"",
    "rows",
    "openStore",
    "connection pool",
    "slab",
    "user list",
    "users",
    "kmalloc",
    "lookup",
    "conn*",
    "data* query",
    "nothing matches this",
];

type Results = Vec<(String, Vec<(i64, u64, u8, Vec<u32>)>)>;

fn results(store: &Store, root: &Path) -> Results {
    QUERIES
        .iter()
        .map(|q| {
            let h = hits(store, root, q)
                .into_iter()
                .map(|h| (h.node.as_i64(), h.score.to_bits(), h.columns.0, h.lines))
                .collect();
            (q.to_string(), h)
        })
        .collect()
}

#[test]
fn cold_index_finds_comments_split_words_and_strings() {
    let (_t, root) = tmp_repo();
    let s = fresh(&root, 2);
    assert_eq!(s.meta(meta_key::TEXT_INDEX).unwrap().as_deref(), Some("1"));
    assert!(s.text_rows().unwrap() >= 8);
    // A word only in the body comment.
    assert_eq!(
        named(&s, &root, "cache folder"),
        [("openStore".into(), vec![3])]
    );
    // A split word of a camel-case name, and the doc comment.
    assert_eq!(first(&s, &root, "opens"), "openStore");
    assert_eq!(first(&s, &root, "pool"), "ConnectionPool");
    // A string literal.
    assert_eq!(
        named(&s, &root, "unable reach"),
        [("openStore".into(), vec![4])]
    );
    assert_eq!(first(&s, &root, "api users"), "loadUsers");
    // A Python docstring, and a C file's row.
    assert_eq!(first(&s, &root, "lazy lookup"), "QuerySet");
    assert_eq!(first(&s, &root, "allocator"), "kernel/slab.c");
    // A name hit ranks above a comment-only hit.
    let db = named(&s, &root, "database");
    assert_eq!(db[0].0, "database_handle");
    assert!(db.iter().any(|(n, _)| n == "QuerySet"));
    // Markdown is not parsed: no rows.
    assert!(!db.iter().any(|(n, _)| n == "README.md"));
}

#[test]
fn phrases_need_adjacent_words_and_report_lines() {
    let (_t, root) = tmp_repo();
    let s = fresh(&root, 2);
    // Both words in many rows, adjacent in three: a comment, a class name
    // and a string.
    let mut loose: Vec<String> = named(&s, &root, "query set")
        .into_iter()
        .map(|x| x.0)
        .collect();
    loose.sort();
    let mut phrase = named(&s, &root, "\"query set\"");
    phrase.sort();
    assert_eq!(
        phrase,
        [
            ("QuerySet".to_string(), vec![1]),
            ("database_handle".to_string(), vec![13]),
            ("reach".to_string(), vec![10]),
        ]
    );
    assert!(loose.len() >= phrase.len());
    // Words present in the row but not next to each other.
    assert!(named(&s, &root, "\"set query\"").is_empty());
    assert!(named(&s, &root, "\"filter query\"").is_empty());
    // A phrase in a doc comment, which is written above its symbol.
    assert_eq!(
        named(&s, &root, "\"opens the store\""),
        [("openStore".to_string(), vec![1])]
    );
    // An unclosed quote opens no phrase.
    assert_eq!(
        named(&s, &root, "\"set query"),
        named(&s, &root, "set query")
    );
    // A one-word phrase is a plain word.
    assert_eq!(named(&s, &root, "\"slab\""), named(&s, &root, "slab"));
}

#[test]
fn hostile_queries_never_fail() {
    let (_t, root) = tmp_repo();
    let s = fresh(&root, 2);
    let long = "w".repeat(1 << 20);
    for q in [
        "\"",
        "\"\"",
        "\"a",
        "*",
        "database*",
        "NEAR(database store)",
        "database OR store",
        "NOT store",
        "{ident}: store",
        "store\0database",
        "\0",
        ")(",
        "",
        " ",
        "'",
        "\\",
        "-store",
        "^store",
        "\"\0\"",
        long.as_str(),
        "\u{0301}",
        "数据库",
    ] {
        let r = text::search(&s, &root, &TextQuery::new(q, 10));
        assert!(r.is_ok(), "{q:.40}: {r:?}");
    }
    // Operators are words that must be found.
    assert!(hits(&s, &root, "database OR store").is_empty());
    assert_eq!(first(&s, &root, "database*"), first(&s, &root, "database"));
}

#[test]
fn same_results_across_runs_and_thread_counts() {
    let (_t, root) = tmp_repo();
    let one = fresh(&root, 1);
    let eight = fresh(&root, 8);
    assert_eq!(one.text_rows().unwrap(), eight.text_rows().unwrap());
    assert_eq!(results(&one, &root), results(&eight, &root));
    assert_eq!(results(&one, &root), results(&one, &root));
}

#[test]
fn a_second_run_over_the_cache_keeps_the_rows() {
    let (tmp, root) = tmp_repo();
    let db = tmp.path().join("index.sqlite");
    let mut s = Store::create(&db).unwrap();
    let first = cold(&root, &mut s, 2, true);
    let want = results(&s, &root);
    let rows = s.text_rows().unwrap();
    // Every file comes from the parse cache; the words are parsed again.
    let again = cold(&root, &mut s, 2, true);
    assert!(again.cache_hits > 0 && again.cache_misses == 0, "{again:?}");
    assert_eq!(first.text_rows, again.text_rows);
    assert_eq!(s.text_rows().unwrap(), rows);
    assert_eq!(results(&s, &root), want);
    // Off: the table is emptied and marked so.
    cold(&root, &mut s, 2, false);
    assert_eq!(s.text_rows().unwrap(), 0);
    assert_eq!(s.meta(meta_key::TEXT_INDEX).unwrap().as_deref(), Some("0"));
    // On again: filled from scratch.
    cold(&root, &mut s, 2, true);
    assert_eq!(results(&s, &root), want);
}

/// A session over a store filled the way `atlas index` fills it.
fn session(root: &Path, cache: &Path, text_on: bool) -> IndexSession {
    let dir = atlas_graph::location::repo_dir_for(cache, &root.canonicalize().unwrap()).unwrap();
    {
        let mut ses = Session::open(&dir).unwrap();
        let mut built = ses.begin_rebuild().unwrap();
        cold(root, &mut built, 2, text_on);
        ses.finish_rebuild(built).unwrap();
    }
    let opts = SessionOptions {
        threads: 2,
        cache_root: Some(cache.to_path_buf()),
        watch: false,
        ..SessionOptions::new(root)
    };
    let s = IndexSession::open(&opts, Box::new(|_| {})).expect("open");
    s.wait_for_history();
    s
}

fn rp(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn changed(paths: &[&str]) -> ChangeBatch {
    ChangeBatch {
        changed: paths.iter().map(|p| rp(p)).collect(),
        ..ChangeBatch::default()
    }
}

/// Every row of the text index is numbered as a stored node (its rowid is
/// the node number, story #385); one row per node holds by construction.
fn assert_rows_consistent(st: &Store) {
    let c = st.raw_connection();
    let q = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        q("SELECT count(*) FROM text_index_docsize WHERE id NOT IN (SELECT id FROM node)"),
        0,
        "text rows of deleted nodes"
    );
}

fn session_results(s: &IndexSession, root: &Path) -> (u64, Results) {
    s.with_store(|st| {
        assert_rows_consistent(st);
        (st.text_rows().unwrap(), results(st, root))
    })
    .unwrap()
}

fn cold_results(root: &Path) -> (u64, Results) {
    let st = fresh(root, 2);
    assert_rows_consistent(&st);
    (st.text_rows().unwrap(), results(&st, root))
}

#[test]
fn saves_keep_the_index_equal_to_a_cold_one() {
    let (tmp, root) = tmp_repo();
    let cache = tmp.path().join("cache");
    let mut s = session(&root, &cache, true);
    assert_eq!(session_results(&s, &root), cold_results(&root));

    // Remove a comment's words, add new ones, in a function whose symbols
    // do not change.
    let edited = LIB.replace("the cache folder is created here", "a fresh vault appears");
    put(&root, "core/src/lib.rs", &edited);
    s.apply_batch(changed(&["core/src/lib.rs"])).unwrap();
    s.with_store(|st| {
        assert!(hits(st, &root, "cache folder").is_empty());
        assert_eq!(first(st, &root, "vault"), "openStore");
    })
    .unwrap();
    assert_eq!(session_results(&s, &root), cold_results(&root));

    // A new symbol, and one removed.
    let edited = edited.replace("pub struct ConnectionPool {\n    size: u32,\n}\n", "")
        + "\npub fn reconnect_later() {}\n";
    put(&root, "core/src/lib.rs", &edited);
    s.apply_batch(changed(&["core/src/lib.rs"])).unwrap();
    s.with_store(|st| {
        assert!(hits(st, &root, "pool").is_empty());
        assert_eq!(first(st, &root, "reconnect"), "reconnect_later");
    })
    .unwrap();
    assert_eq!(session_results(&s, &root), cold_results(&root));

    // A new file, then a deleted one.
    put(
        &root,
        "tools/extra.py",
        "def vault_keeper():\n    return 'spare'\n",
    );
    s.apply_batch(changed(&["tools/extra.py"])).unwrap();
    assert_eq!(session_results(&s, &root), cold_results(&root));
    std::fs::remove_file(root.join("tools/query.py")).unwrap();
    s.apply_batch(ChangeBatch {
        removed: vec![rp("tools/query.py")],
        ..ChangeBatch::default()
    })
    .unwrap();
    s.with_store(|st| {
        assert!(hits(st, &root, "lazy lookup").is_empty());
        assert!(
            hits(st, &root, "\"query set\"")
                .iter()
                .all(|h| { st.node(h.node).unwrap().unwrap().name != "QuerySet" })
        );
    })
    .unwrap();
    assert_eq!(session_results(&s, &root), cold_results(&root));
    s.shutdown();
}

#[test]
fn a_session_without_the_text_index_does_not_fill_it() {
    let (tmp, root) = tmp_repo();
    let cache = tmp.path().join("cache");
    let mut s = session(&root, &cache, false);
    put(
        &root,
        "core/src/lib.rs",
        &format!("{LIB}\npub fn vault() {{}}\n"),
    );
    s.apply_batch(changed(&["core/src/lib.rs"])).unwrap();
    s.with_store(|st| {
        assert_eq!(st.text_rows().unwrap(), 0);
        assert!(hits(st, &root, "vault").is_empty());
    })
    .unwrap();
    s.shutdown();
}

#[test]
fn columns_filter_and_hits_name_their_columns() {
    let (_t, root) = tmp_repo();
    let s = fresh(&root, 2);
    let q = TextQuery {
        columns: Columns::STRING,
        ..TextQuery::new("server", 10)
    };
    let h = text::search(&s, &root, &q).unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].columns, Columns::STRING);
    let q = TextQuery {
        columns: Columns::IDENT,
        ..TextQuery::new("server", 10)
    };
    assert!(text::search(&s, &root, &q).unwrap().is_empty());
    let _ = NodeId(0);
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let t = e.file_type().unwrap();
        let target = to.join(e.file_name());
        if t.is_dir() {
            if e.file_name() != ".git" {
                copy_tree(&e.path(), &target);
            }
        } else if t.is_file() {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// Save one file of django 50 times through the update path, with the text
/// index filled and without: median and p95 of the update, in a copy of the
/// checkout (`ATLAS_TEST_REPOS`, `ATLAS_TEXT_FILE` picks another file).
#[test]
#[ignore = "needs the test repositories"]
fn measure_save_with_and_without_text() {
    let base = PathBuf::from(std::env::var("ATLAS_TEST_REPOS").expect("ATLAS_TEST_REPOS"));
    let rel = std::env::var("ATLAS_TEXT_FILE").unwrap_or("django/db/models/query.py".into());
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("django");
    copy_tree(&base.join("django"), &root);
    let body = std::fs::read_to_string(root.join(&rel)).unwrap();
    for on in [false, true] {
        let cache = tmp.path().join(format!("cache-{on}"));
        let mut s = session(&root, &cache, on);
        let mut times = Vec::new();
        for i in 0..50 {
            put(&root, &rel, &format!("{body}\n# save {i}\n"));
            let t = std::time::Instant::now();
            s.apply_batch(changed(&[rel.as_str()])).unwrap();
            times.push(t.elapsed().as_secs_f64() * 1e3);
        }
        put(&root, &rel, &body);
        times.sort_by(f64::total_cmp);
        let rows = s.with_store(|st| st.text_rows().unwrap()).unwrap();
        println!(
            "save {rel} ({} lines), text index {}: median {:.1} ms, p95 {:.1} ms, max {:.1} ms ({rows} rows)",
            body.lines().count(),
            if on { "on" } else { "off" },
            times[25],
            times[47],
            times[49]
        );
        s.shutdown();
    }
}

#[test]
fn prefixes_and_word_lists() {
    let (_t, root) = tmp_repo();
    let s = fresh(&root, 2);
    // Search as you type: "connection po" finds ConnectionPool.
    let q = TextQuery {
        prefix_last: true,
        ..TextQuery::new("connection po", 10)
    };
    let h = text::search(&s, &root, &q).unwrap();
    assert_eq!(s.node(h[0].node).unwrap().unwrap().name, "ConnectionPool");
    assert_eq!(h[0].lines, [8]);
    assert!(named(&s, &root, "connection po").is_empty());
    // A topic's words, any of them.
    let q = TextQuery {
        any: true,
        columns: Columns::IDENT,
        ..TextQuery::new("kmalloc pool reconnect", 10)
    };
    let mut got: Vec<String> = s
        .search_text(&q)
        .unwrap()
        .iter()
        .map(|h| s.node(h.node).unwrap().unwrap().name)
        .collect();
    got.sort();
    assert_eq!(got, ["ConnectionPool", "kmalloc_pages"]);
}

#[test]
fn a_cancelled_run_marks_the_index_incomplete() {
    let (tmp, root) = tmp_repo();
    let db = tmp.path().join("index.sqlite");
    let mut s = Store::create(&db).unwrap();
    cold(&root, &mut s, 2, true);
    put(&root, "tools/new.py", "def fresh_words():\n    pass\n");
    let cancel = AtomicBool::new(false);
    let opts = IndexOptions {
        threads: 2,
        text: true,
        ..IndexOptions::new(&root)
    };
    let stop = |e: atlas_index::IndexEvent| {
        if matches!(
            e,
            atlas_index::IndexEvent::StageStarted(atlas_index::Stage::Parse)
        ) {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    };
    assert!(index_cold(&opts, &mut s, &stop, &cancel).is_err());
    assert_eq!(s.meta(meta_key::TEXT_INDEX).unwrap().as_deref(), Some("0"));
    // The next run fills it again, new file included.
    cold(&root, &mut s, 2, true);
    assert_eq!(s.meta(meta_key::TEXT_INDEX).unwrap().as_deref(), Some("1"));
    assert_eq!(first(&s, &root, "fresh words"), "fresh_words");
}

#[test]
fn greek_identifiers_are_found_as_typed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    put(&root, "g.py", "def ΟΔΟΣ():\n    return 1\n");
    let s = fresh(&root, 1);
    assert_eq!(first(&s, &root, "ΟΔΟΣ"), "ΟΔΟΣ");
    assert_eq!(hits(&s, &root, "ΟΔΟΣ")[0].lines, [1]);
}

/// Total matching lines of the first hit whose file path ends with `tail`.
fn counted(store: &Store, root: &Path, q: &TextQuery, tail: &str) -> (Vec<u32>, u32) {
    let h = text::search(store, root, q).unwrap();
    let h = h
        .into_iter()
        .find(|h| {
            let n = store.node(h.node).unwrap().unwrap();
            String::from_utf8_lossy(n.path.as_bytes()).ends_with(tail)
        })
        .unwrap_or_else(|| panic!("no hit in {tail}"));
    (h.lines, h.matching_lines)
}

#[test]
fn hits_carry_the_total_of_matching_lines() {
    let (_t, root) = tmp_repo();
    put(
        &root,
        "notes/many.rs",
        "// zebra one\n// zebra two\n// x\n// zebra three\n// zebra four\n// zebra five\n",
    );
    put(
        &root,
        "notes/three.rs",
        "// zebra a\n// zebra b\n// zebra c\n",
    );
    put(
        &root,
        "notes/phrase.rs",
        "// red zebra\n// red zebra\n// red zebra\n// red zebra\n// red cat\n",
    );
    let s = fresh(&root, 2);
    let q = TextQuery::new("zebra", 50);
    // More lines than are shown: three shown, five in all.
    assert_eq!(counted(&s, &root, &q, "many.rs"), (vec![1, 2, 4], 5));
    // Exactly as many as are shown.
    assert_eq!(counted(&s, &root, &q, "three.rs"), (vec![1, 2, 3], 3));
    // A phrase counts the lines holding it.
    let q = TextQuery::new("\"red zebra\"", 50);
    assert_eq!(counted(&s, &root, &q, "phrase.rs"), (vec![1, 2, 3], 4));
    // A prefix as you type.
    let q = TextQuery {
        prefix_last: true,
        ..TextQuery::new("zeb", 50)
    };
    assert_eq!(counted(&s, &root, &q, "many.rs"), (vec![1, 2, 4], 5));
}

#[test]
fn a_plain_comment_above_a_symbol_is_a_line_of_the_file() {
    let (_t, root) = tmp_repo();
    put(
        &root,
        "notes/above.rs",
        "// quokka one\n\n// quokka two\nfn go() {}\n",
    );
    let s = fresh(&root, 2);
    let q = TextQuery::new("quokka", 50);
    assert_eq!(counted(&s, &root, &q, "above.rs"), (vec![1, 3], 2));
    // A block comment and a pointer statement are not docs either; `///` is.
    put(
        &root,
        "notes/kinds.rs",
        "/* quokka block\n * note\n */\nfn a() {}\n*quokka = 1;\nfn b() {}\n/// quokka doc\nfn c() {}\n",
    );
    let s = fresh(&root, 2);
    let h = text::search(&s, &root, &q).unwrap();
    let file = h
        .iter()
        .find(|h| {
            let n = s.node(h.node).unwrap().unwrap();
            !n.file.is_some_and(|f| f != n.id)
                && String::from_utf8_lossy(n.path.as_bytes()).ends_with("kinds.rs")
        })
        .expect("file hit");
    assert_eq!(file.lines, vec![1, 5]);
}
