//! Topic search through the pipeline (story #347): imports confirmed by
//! parsing, lines read from the files, a project's `.atlas/topics.toml`,
//! a store without a text index, and determinism across runs.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use atlas_graph::Store;
use atlas_graph::search::NameIndex;
use atlas_graph::topic::{Evidence, Source, Strength, TopicOptions, TopicResult, TopicTable};
use atlas_index::topic::{load_table, search};
use atlas_index::{IndexOptions, index_cold};

fn put(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn fixture(root: &Path) {
    put(
        root,
        "core/Cargo.toml",
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\n",
    );
    put(
        root,
        "core/src/lib.rs",
        "mod config;\nuse sqlx::PgPool;\nuse config::Settings;\n\n/// Opens the database.\npub fn open(p: &PgPool) {}\n",
    );
    put(root, "core/src/config.rs", "pub struct Settings;\n");
    put(
        root,
        "core/src/debug.rs",
        "pub fn dbg_print() {}\npub struct DbgState;\n",
    );
    put(
        root,
        "tools/pyproject.toml",
        "[project]\nname = \"tools\"\n",
    );
    put(
        root,
        "tools/tools/models.py",
        "import os\nfrom sqlalchemy.orm import Session\n\n\nclass Ledger:\n    # keeps the ledger rows\n    pass\n",
    );
    put(
        root,
        "tools/tools/local.py",
        "from . import sqlalchemy\n\n\ndef run():\n    return sqlalchemy\n",
    );
    put(
        root,
        "web/package.json",
        "{\"name\": \"web\", \"version\": \"1.0.0\"}\n",
    );
    put(
        root,
        "web/src/pool.ts",
        "import { Pool } from \"pg\";\n// a database pool\nexport const pool = new Pool();\n",
    );
    put(
        root,
        "web/src/http.ts",
        "import nock from \"nock\";\nexport const intercept = nock;\n",
    );
    put(
        root,
        "web/src/app.test.ts",
        "import { expect, test } from \"vitest\";\ntest(\"x\", () => expect(1).toBe(1));\n",
    );
}

fn tmp_repo() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    fixture(&root);
    (tmp, root.canonicalize().unwrap())
}

fn indexed(root: &Path, threads: usize, text: bool) -> Store {
    indexed_with(root, threads, text, false)
}

fn indexed_with(root: &Path, threads: usize, text: bool, refs: bool) -> Store {
    let mut s = Store::in_memory().unwrap();
    let opts = IndexOptions {
        threads,
        text,
        refs,
        ..IndexOptions::new(root)
    };
    index_cold(&opts, &mut s, &|_| {}, &AtomicBool::new(false)).expect("index");
    s
}

fn query(store: &Store, root: &Path, table: &TopicTable, q: &str) -> TopicResult {
    let names = NameIndex::from_store(store).unwrap();
    search(store, root, &names, table, q, TopicOptions::default())
        .unwrap()
        .unwrap()
}

fn reasons(r: &TopicResult, path: &str) -> Vec<String> {
    r.matches
        .iter()
        .find(|m| m.path == path)
        .map(|m| {
            m.reasons
                .iter()
                .map(|x| match x.line {
                    Some(l) => format!("{} :{l}", x.evidence.describe()),
                    None => x.evidence.describe(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn strip_times(mut r: TopicResult) -> TopicResult {
    for s in &mut r.sources {
        s.ms = None;
    }
    r
}

#[test]
fn imports_are_confirmed_by_parsing_with_lines() {
    let (_tmp, root) = tmp_repo();
    let store = indexed(&root, 2, true);
    let r = query(&store, &root, &TopicTable::shipped(), "database");
    assert_eq!(r.topic.id, "database");
    let lib = reasons(&r, "core/src/lib.rs");
    assert!(lib.contains(&"imports sqlx :2".to_owned()), "{lib:?}");
    assert!(
        lib.contains(&"comment says database :5".to_owned()),
        "{lib:?}"
    );
    let models = reasons(&r, "tools/tools/models.py");
    assert!(
        models.contains(&"imports sqlalchemy :2".to_owned()),
        "{models:?}"
    );
    assert!(
        models.contains(&"file name has models".to_owned()),
        "{models:?}"
    );
    let pool = reasons(&r, "web/src/pool.ts");
    assert!(pool.contains(&"imports pg :1".to_owned()), "{pool:?}");
    // A relative import named like a package is not the package.
    assert!(
        !reasons(&r, "tools/tools/local.py")
            .iter()
            .any(|x| x.starts_with("imports"))
    );
    // `dbg` is not `db`.
    assert!(reasons(&r, "core/src/debug.rs").is_empty());
    for p in [
        "core/src/lib.rs",
        "tools/tools/models.py",
        "web/src/pool.ts",
    ] {
        let m = r.matches.iter().find(|m| m.path == p).unwrap();
        assert_eq!(m.strength, Strength::Strong, "{p}");
    }
    let imp = r
        .sources
        .iter()
        .find(|s| s.source == Source::Imports)
        .unwrap();
    assert!(imp.available && imp.ms.is_some());
    // `mod config;` makes `config::Settings` local, not the `config` crate.
    let c = query(&store, &root, &TopicTable::shipped(), "config");
    assert!(
        !reasons(&c, "core/src/lib.rs")
            .iter()
            .any(|x| x.starts_with("imports"))
    );
}

#[test]
fn imports_come_from_the_parse_cache_when_it_holds_them() {
    let (_tmp, root) = tmp_repo();
    let parsed = query(
        &indexed(&root, 2, true),
        &root,
        &TopicTable::shipped(),
        "database",
    );
    let store = indexed_with(&root, 2, true, true);
    let cached = query(&store, &root, &TopicTable::shipped(), "database");
    let imp = cached
        .sources
        .iter()
        .find(|s| s.source == Source::Imports)
        .unwrap();
    assert!(
        imp.note.contains("4 from the parse cache, 0 parsed"),
        "{}",
        imp.note
    );
    assert_eq!(strip_times(parsed).matches, strip_times(cached).matches);
}

#[test]
fn tests_topic_finds_test_files_and_framework_imports() {
    let (_tmp, root) = tmp_repo();
    let store = indexed(&root, 2, true);
    let r = query(&store, &root, &TopicTable::shipped(), "tests");
    let first = &r.matches[0];
    assert_eq!(first.path, "web/src/app.test.ts");
    assert_eq!(first.reasons[0].evidence.describe(), "test file");
    // A file Strong by its kind is not parsed for imports; another is.
    assert!(
        !reasons(&r, "web/src/app.test.ts")
            .iter()
            .any(|x| x.starts_with("imports"))
    );
    assert_eq!(
        reasons(&r, "web/src/http.ts")[0],
        "imports nock :1".to_owned()
    );
    let imp = r
        .sources
        .iter()
        .find(|s| s.source == Source::Imports)
        .unwrap();
    assert!(
        imp.note.contains("1 already strong by kind"),
        "{}",
        imp.note
    );
}

#[test]
fn without_a_text_index_text_and_imports_are_unavailable() {
    let (_tmp, root) = tmp_repo();
    let store = indexed(&root, 2, false);
    let r = query(&store, &root, &TopicTable::shipped(), "database");
    for src in [Source::Text, Source::Imports] {
        let s = r.sources.iter().find(|s| s.source == src).unwrap();
        assert!(!s.available, "{src:?}");
        assert!(!s.note.is_empty());
    }
    // Path evidence still answers.
    assert_eq!(
        reasons(&r, "tools/tools/models.py"),
        ["file name has models"]
    );
    assert!(r.matches.iter().all(|m| {
        m.reasons
            .iter()
            .all(|x| !matches!(x.evidence, Evidence::Imports(_)))
    }));
}

#[test]
fn same_store_same_query_same_result() {
    let (_tmp, root) = tmp_repo();
    let a = indexed(&root, 1, true);
    let b = indexed(&root, 4, true);
    let t = TopicTable::shipped();
    for q in ["database", "API", "tests", "config", "ledger", "zzqx"] {
        let x = strip_times(query(&a, &root, &t, q));
        assert_eq!(x, strip_times(query(&a, &root, &t, q)), "{q} repeats");
        assert_eq!(
            x,
            strip_times(query(&b, &root, &t, q)),
            "{q} on another run"
        );
    }
}

#[test]
fn a_project_file_adds_and_overrides_topics() {
    let (_tmp, root) = tmp_repo();
    put(
        &root,
        ".atlas/topics.toml",
        "[[topic]]\nid = \"payments\"\ntitle = \"Money\"\naliases = [\"ledger\"]\nwords = [\"ledger\"]\n",
    );
    let loaded = load_table(&root);
    assert!(loaded.project && loaded.error.is_none());
    assert_eq!(loaded.table.get("payments").unwrap().title, "Money");
    let store = indexed(&root, 2, true);
    let r = query(&store, &root, &loaded.table, "ledger");
    assert_eq!(r.topic.id, "payments");
    assert!(!r.fallback);
    let models = reasons(&r, "tools/tools/models.py");
    assert!(
        models.contains(&"name Ledger has ledger :5".to_owned()),
        "{models:?}"
    );
    assert!(
        models.contains(&"comment says ledger :6".to_owned()),
        "{models:?}"
    );
}

#[test]
fn a_bad_project_file_is_reported_and_the_shipped_table_used() {
    let (_tmp, root) = tmp_repo();
    let shipped = TopicTable::shipped();
    for body in [
        "[[topic]\nid = \"x\"\n",
        "[[topic]]\nid = \"x\"\nfolders = [\"../../etc\"]\n",
        "[[topic]]\nid = \"x\"\nunknown = 1\n",
    ] {
        put(&root, ".atlas/topics.toml", body);
        let l = load_table(&root);
        assert!(!l.project);
        assert!(
            l.error
                .as_deref()
                .unwrap()
                .starts_with(".atlas/topics.toml"),
            "{l:?}"
        );
        assert_eq!(l.table, shipped);
    }
    std::fs::write(root.join(".atlas/topics.toml"), vec![b'#'; 300 * 1024]).unwrap();
    assert!(load_table(&root).error.unwrap().contains("larger"));
    std::fs::write(root.join(".atlas/topics.toml"), [0xff, 0xfe, 0]).unwrap();
    assert!(load_table(&root).error.unwrap().contains("UTF-8"));
    std::fs::remove_file(root.join(".atlas/topics.toml")).unwrap();
    let l = load_table(&root);
    assert!(!l.project && l.error.is_none());
}

#[cfg(unix)]
#[test]
fn a_linked_project_file_is_not_followed() {
    let (tmp, root) = tmp_repo();
    let outside = tmp.path().join("outside.toml");
    std::fs::write(&outside, "[[topic]]\nid = \"x\"\nwords = [\"secret\"]\n").unwrap();
    std::fs::create_dir_all(root.join(".atlas")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".atlas/topics.toml")).unwrap();
    let l = load_table(&root);
    assert!(l.error.unwrap().contains("not a regular file"));
    assert!(l.table.get("x").is_none());
    // A linked `.atlas` folder is refused too.
    std::fs::remove_dir_all(root.join(".atlas")).unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("topics.toml"), "[[topic]]\nid = \"x\"\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join(".atlas")).unwrap();
    assert!(
        load_table(&root)
            .error
            .unwrap()
            .contains("not a regular file")
    );
}

#[test]
fn an_empty_store_and_unknown_words_degrade() {
    let (_tmp, root) = tmp_repo();
    let empty = Store::in_memory().unwrap();
    let r = query(&empty, &root, &TopicTable::shipped(), "database");
    assert!(r.matches.is_empty());
    let store = indexed(&root, 2, true);
    let r = query(&store, &root, &TopicTable::shipped(), "zzqx");
    assert!(r.fallback && r.matches.is_empty());
    let names = NameIndex::from_store(&store).unwrap();
    assert!(
        search(
            &store,
            &root,
            &names,
            &TopicTable::shipped(),
            " ",
            TopicOptions::default()
        )
        .unwrap()
        .is_none()
    );
}
