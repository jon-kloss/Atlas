//! The briefing and first-tour data (story #366): the fixture golden,
//! thread counts, traceability of every sentence and quote, the missing
//! cases (no edges, no history, no git, no files), and template coverage.
//!
//! `ATLAS_BLESS=1` rewrites `testdata/golden/fixture-repo-briefing.json`;
//! explain any difference in the pull request.
//!
//! Repositories with history are built in a temporary folder with made-up
//! authors at example.com; tests that need the `git` binary print a reason
//! and return when it is missing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use atlas_core::{Confidence, EdgeKind, NodeKind, RepoPath};
use atlas_graph::schema::meta_key;
use atlas_graph::{EdgeRow, SiteRow, Store};
use atlas_index::briefing::text::{Source, Template, render};
use atlas_index::briefing::{
    Briefing, BriefingInputs, HistoryInput, MissingKind, RowKind, StopKind, briefing,
    build_briefing, check_folder, open_store,
};
use atlas_index::{
    HistoryOptions, IndexOptions, LinkOptions, index_cold, index_history, index_links,
};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn golden_path() -> PathBuf {
    repo_root().join("testdata/golden/fixture-repo-briefing.json")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

fn put(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn cold(root: &Path, threads: usize, refs: bool) -> Store {
    let mut store = Store::in_memory().unwrap();
    index_cold(
        &IndexOptions {
            threads,
            refs,
            ..IndexOptions::new(root)
        },
        &mut store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .expect("index");
    store
}

fn links(store: &mut Store, threads: usize) {
    index_links(
        &LinkOptions {
            threads,
            ..LinkOptions::new()
        },
        store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .expect("links");
}

fn history(root: &Path, store: &mut Store, threads: usize) {
    index_history(
        root,
        &HistoryOptions {
            threads,
            ..HistoryOptions::default()
        },
        store,
        &|_| {},
        &AtomicBool::new(false),
    )
    .expect("history");
}

fn fixture(threads: usize) -> (tempfile::TempDir, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fixture-repo");
    copy_tree(&repo_root().join("testdata/fixture-repo"), &root);
    let mut store = cold(&root, threads, true);
    links(&mut store, threads);
    (tmp, store)
}

/// Every sentence re-renders from its template and values, every node a
/// value or quote names is stored with that path, and every quote is the
/// file's own text.
fn check_traceable(store: &Store, b: &Briefing) {
    check_tour(b);
    let root = PathBuf::from(store.meta(meta_key::ROOT).unwrap().unwrap());
    let node_ok = |id, path: &str| {
        let row = store
            .node(id)
            .unwrap()
            .unwrap_or_else(|| panic!("{path} is not stored"));
        assert_eq!(row.path.display().to_string(), path, "{id}");
        row
    };
    for s in b.sentences() {
        let again = render(s.template, s.values.clone()).expect("renders");
        assert_eq!(again.text, s.text);
        for v in &s.values {
            match &v.source {
                Source::Node { node } => {
                    node_ok(node.id, &node.path);
                }
                Source::Manifest { node, field } => {
                    let row = node_ok(node.id, &node.path);
                    assert_eq!(row.kind, NodeKind::File);
                    let name = row.path.file_name().unwrap();
                    assert!(
                        [
                            &b"Cargo.toml"[..],
                            b"package.json",
                            b"pyproject.toml",
                            b"go.mod"
                        ]
                        .contains(&name),
                        "{field} of {}",
                        node.path
                    );
                }
                Source::Count { scope, .. } => {
                    if let Some(n) = scope {
                        node_ok(n.id, &n.path);
                    }
                    assert!(v.text.parse::<u64>().is_ok(), "{}", v.text);
                }
                Source::ManifestKinds { scope } => {
                    if let Some(n) = scope {
                        node_ok(n.id, &n.path);
                    }
                }
                Source::Language => {}
                Source::History { since, until } => {
                    assert!(since <= until);
                    assert_eq!(
                        store.meta(meta_key::HISTORY_STATE).unwrap().as_deref(),
                        Some("walked")
                    );
                }
            }
        }
    }
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    for q in b.quotes() {
        node_ok(q.node.id, &q.node.path);
        let text = std::fs::read_to_string(
            RepoPath::try_from(q.node.path.as_str())
                .unwrap()
                .to_os(&root),
        )
        .unwrap();
        let span = match q.lines {
            Some([a, z]) => text
                .lines()
                .skip(a as usize - 1)
                .take((z - a + 1) as usize)
                .collect::<Vec<_>>()
                .join("\n"),
            None => text.clone(),
        };
        assert!(
            squash(&span).contains(&squash(&q.text)),
            "quote of {} is not its text: {:?}",
            q.node.path,
            q.text
        );
    }
}

fn templates_of(b: &Briefing) -> BTreeSet<String> {
    b.sentences()
        .iter()
        .map(|s| format!("{:?}", s.template))
        .collect()
}

#[test]
fn fixture_golden_and_thread_counts() {
    let (_t1, s1) = fixture(1);
    let (_t4, s4) = fixture(4);
    let b1 = briefing(&s1).unwrap();
    let j1 = b1.to_json();
    assert_eq!(j1, briefing(&s4).unwrap().to_json(), "1 against 4 threads");
    assert_eq!(j1, briefing(&s1).unwrap().to_json(), "a second run");
    check_traceable(&s1, &b1);
    assert!(
        !j1.contains("/tmp") && !j1.contains("\\"),
        "no absolute paths"
    );
    if std::env::var_os("ATLAS_BLESS").is_some() {
        std::fs::write(golden_path(), &j1).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(golden_path())
        .expect("golden file; ATLAS_BLESS=1 writes it")
        .replace("\r\n", "\n");
    assert_eq!(
        j1, golden,
        "the briefing of the fixture changed; ATLAS_BLESS=1 rewrites the golden"
    );
}

#[test]
fn without_edges_the_rows_that_need_them_say_so() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("fixture-repo");
    copy_tree(&repo_root().join("testdata/fixture-repo"), &root);
    let store = cold(&root, 2, false);
    let b = briefing(&store).unwrap();
    check_traceable(&store, &b);
    let missing: Vec<MissingKind> = b.missing.iter().map(|m| m.what).collect();
    assert_eq!(missing, [MissingKind::Edges, MissingKind::History]);
    for kind in [RowKind::Landmarks, RowKind::WatchOut, RowKind::Boundaries] {
        let r = b.rows.iter().find(|r| r.kind == kind).unwrap();
        assert_eq!(r.missing.as_ref().map(|m| m.what), Some(MissingKind::Edges));
        assert!(r.sentences.is_empty());
    }
    // The stops that need edges are left out, not shown empty (#579).
    check_tour(&b);
    for kind in [StopKind::OnePathThrough, StopKind::Heart] {
        assert!(b.tour.iter().all(|s| s.kind != kind), "{kind:?}");
    }
    // The short form still has its three rows.
    assert_eq!(
        b.short,
        [RowKind::WhatThisIs, RowKind::Parts, RowKind::FrontDoor]
    );
    let stops: Vec<StopKind> = b.tour.iter().map(|s| s.kind).collect();
    assert_eq!(
        stops,
        [StopKind::City, StopKind::FrontDoor, StopKind::WhereNext]
    );
}

/// The tour rule of #579: every stop has a camera target and no missing
/// data, "where next" comes last and never alone, and the stops keep the
/// order of decision 0040.
fn check_tour(b: &Briefing) {
    let order = [
        StopKind::City,
        StopKind::FrontDoor,
        StopKind::OnePathThrough,
        StopKind::Heart,
        StopKind::OutsideWorld,
        StopKind::WhereNext,
    ];
    let at = |k: StopKind| order.iter().position(|&o| o == k).unwrap();
    for w in b.tour.windows(2) {
        assert!(at(w[0].kind) < at(w[1].kind), "{:?}", b.tour);
    }
    for s in &b.tour {
        assert!(s.missing.is_none(), "{:?}", s.kind);
        if s.kind == StopKind::WhereNext {
            assert!(b.tour.len() > 1, "where next alone");
        } else {
            assert!(!s.camera.is_empty(), "{:?} has no camera", s.kind);
        }
    }
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

const T0: i64 = 1_700_000_000;
const DAY: i64 = 86_400;

fn git_as(dir: &Path, who: &str, secs: i64, args: &[&str]) {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let date = format!("@{secs} +0000");
    let email = format!("{}@example.com", who.to_lowercase());
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", who)
        .env("GIT_AUTHOR_EMAIL", &email)
        .env("GIT_COMMITTER_NAME", who)
        .env("GIT_COMMITTER_EMAIL", &email)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn commit(root: &Path, who: &str, day: i64) {
    git_as(root, who, T0 + day * DAY, &["add", "-A"]);
    git_as(root, who, T0 + day * DAY, &["commit", "-q", "-m", "change"]);
}

/// A workspace of three crates (app uses core and util, core uses util), a
/// unit with no code, architecture documents, and a cycle in core.
fn write_rich(root: &Path) {
    put(
        root,
        "README.md",
        "# Demo\n\n[![ci](https://example.com/b.svg)](https://example.com)\n\nDemo is a small tool\nthat shows things. It has three crates.\n\n## Use\n\nRun it.\n",
    );
    put(root, "ARCHITECTURE.md", "# Architecture\n");
    put(root, "CONTRIBUTING.md", "# Contributing\n");
    put(root, "docs/adr/0001-start.md", "# Start\n");
    put(root, "docs/guide.md", "# Guide\n");
    put(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"app\", \"core\", \"util\"]\n",
    );
    put(
        root,
        "app/Cargo.toml",
        "[package]\nname = \"app\"\ndescription = \"The command-line front end.\"\n\n[dependencies]\ncore = { path = \"../core\" }\nclap = \"4\"\nserde = \"1\"\n",
    );
    put(root, "app/src/main.rs", "mod cli;\nfn main() {}\n");
    put(root, "app/src/cli.rs", "pub fn parse() {}\n");
    put(
        root,
        "core/Cargo.toml",
        "[package]\nname = \"core\"\n\n[dependencies]\nutil = { path = \"../util\" }\nserde = \"1\"\n",
    );
    put(
        root,
        "core/README.md",
        "# core\n\nCore logic for the demo,\ne.g. the engine. It holds state.\n",
    );
    put(root, "core/src/lib.rs", "pub fn run() {}\n");
    put(root, "core/src/a.rs", "pub fn a() {}\n");
    put(root, "core/src/b.rs", "pub fn b() {}\n");
    put(root, "util/Cargo.toml", "[package]\nname = \"util\"\n");
    put(root, "util/src/lib.rs", "pub fn helper() {}\n");
    put(root, "util/src/more.rs", "pub fn more() {}\n");
    put(root, "assets/package.json", "{ \"name\": \"assets\" }\n");
    put(root, "assets/logo.svg", "<svg/>\n");
}

/// File-level edges written straight into the store, so the test does not
/// depend on what the resolvers find.
fn add_edges(store: &mut Store, edges: &[(&str, &str, EdgeKind, Confidence)]) {
    let id = |s: &Store, p: &str| {
        s.node_by_path(&RepoPath::try_from(p).unwrap(), NodeKind::File)
            .unwrap()
            .unwrap_or_else(|| panic!("{p}"))
            .id
    };
    let mut by_src: Vec<(&str, Vec<EdgeRow>, Vec<SiteRow>)> = Vec::new();
    for (i, &(src, dst, kind, confidence)) in edges.iter().enumerate() {
        let (s, d) = (id(store, src), id(store, dst));
        let row = EdgeRow {
            src: s,
            dst: d,
            kind,
            confidence,
            count: 1,
        };
        let site = SiteRow {
            src: s,
            dst: d,
            kind,
            file: s,
            line: i as u32 + 1,
        };
        match by_src.iter_mut().find(|(p, _, _)| *p == src) {
            Some((_, e, si)) => {
                e.push(row);
                si.push(site);
            }
            None => by_src.push((src, vec![row], vec![site])),
        }
    }
    for (src, e, si) in by_src {
        let file = id(store, src);
        store
            .write(|tx| tx.replace_file_edges(file, &e, &si))
            .unwrap();
    }
}

fn rich_edges(store: &mut Store) {
    use Confidence::*;
    use EdgeKind::*;
    add_edges(
        store,
        &[
            ("app/src/main.rs", "core/src/lib.rs", Imports, Exact),
            ("app/src/main.rs", "app/src/cli.rs", Imports, Resolved),
            ("app/src/cli.rs", "util/src/lib.rs", Calls, Likely),
            ("core/src/lib.rs", "util/src/lib.rs", Calls, Resolved),
            ("core/src/lib.rs", "core/src/a.rs", Imports, Resolved),
            ("core/src/a.rs", "core/src/b.rs", Imports, Resolved),
            ("core/src/b.rs", "core/src/a.rs", Imports, Resolved),
            ("core/src/b.rs", "util/src/lib.rs", Calls, Resolved),
            ("util/src/more.rs", "util/src/lib.rs", Imports, Possible),
        ],
    );
}

fn rich(threads: usize) -> (tempfile::TempDir, PathBuf, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("demo");
    write_rich(&root);
    git_as(&root, "Ann", T0, &["init", "-q"]);
    commit(&root, "Ann", 0);
    for day in 1..6 {
        put(
            &root,
            "core/src/lib.rs",
            &format!("pub fn run() {{ {day} }}\n"),
        );
        commit(&root, if day % 2 == 0 { "Ann" } else { "Bo" }, day * 30);
    }
    put(&root, "app/src/cli.rs", "pub fn parse() { 1 }\n");
    commit(&root, "Cy", 200);
    let mut store = cold(&root, threads, false);
    rich_edges(&mut store);
    history(&root, &mut store, threads);
    (tmp, root, store)
}

#[test]
fn a_rich_repository_fills_every_row() {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    let (_tmp, _root, store) = rich(2);
    let b = briefing(&store).unwrap();
    check_traceable(&store, &b);
    let json = b.to_json();
    for name in ["Ann", "Bo\"", "Cy", "example.com"] {
        assert!(!json.contains(name), "author data in the output: {name}");
    }
    assert!(b.missing.is_empty(), "{:?}", b.missing);
    assert!(b.rows.iter().all(|r| r.missing.is_none()));
    let row = |k: RowKind| b.rows.iter().find(|r| r.kind == k).unwrap();
    let texts = |k: RowKind| {
        row(k)
            .sentences
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        row(RowKind::WhatThisIs).quote.as_ref().unwrap().text,
        "Demo is a small tool that shows things. It has three crates."
    );
    assert_eq!(
        texts(RowKind::Parts),
        ["19 files in 4 units.", "Most code files are Rust (100%)."]
    );
    assert_eq!(
        texts(RowKind::FrontDoor),
        [
            "The app program starts in app/src/main.rs ([package] with src/main.rs in app/Cargo.toml)."
        ]
    );
    assert_eq!(
        texts(RowKind::Landmarks)[0],
        "5 files depend on util/src/lib.rs, directly or through others."
    );
    assert_eq!(
        texts(RowKind::OutsideWorld),
        [
            "2 outside packages are declared in manifests.",
            "serde is declared by 2 of 4 units.",
            "clap is declared by 1 of 4 units."
        ]
    );
    // The window ends at the newest commit (day 200): it holds that commit
    // and those of days 120 and 150.
    assert_eq!(
        texts(RowKind::WhereTheActionIs),
        [
            "core/src had 2 file changes in the 90 days to 2024-06-01.",
            "app/src had 1 file change in the 90 days to 2024-06-01."
        ]
    );
    assert_eq!(
        texts(RowKind::WhoToAsk)[0],
        "3 people have commits in the stored history."
    );
    assert!(texts(RowKind::WhoToAsk)[1].starts_with("core: 2 people; the most active made"));
    assert_eq!(
        texts(RowKind::WatchOut),
        ["2 files in core/src depend on each other in a loop."]
    );
    assert_eq!(
        texts(RowKind::Boundaries),
        [
            "Nothing in util depends on core; 2 files in core depend on util.",
            "Nothing in core depends on app; 1 file in app depends on core.",
            "Nothing in util depends on app; 1 file in app depends on util."
        ]
    );
    assert_eq!(
        texts(RowKind::BigPicture),
        [
            "An architecture document: ARCHITECTURE.md.",
            "A contributing guide: CONTRIBUTING.md.",
            "A folder of decision records: docs/adr.",
            "A documentation folder: docs."
        ]
    );
    let purposes: Vec<String> = b
        .purposes
        .iter()
        .map(|p| match (&p.quote, &p.sentence) {
            (Some(q), _) => format!("{}: \"{}\"", p.node.path, q.text),
            (_, Some(s)) => format!("{}: {}", p.node.path, s.text),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(
        purposes,
        [
            "app: \"The command-line front end.\"",
            "assets: A package with 2 files and no code Atlas reads.",
            "core: \"Core logic for the demo, e.g. the engine.\"",
            "util: A Rust crate with 3 files."
        ]
    );
    let core_quote = b.purposes[2].quote.as_ref().unwrap();
    assert_eq!(core_quote.lines, Some([3, 4]));
    let stops: Vec<StopKind> = b.tour.iter().map(|s| s.kind).collect();
    assert_eq!(
        stops,
        [
            StopKind::City,
            StopKind::FrontDoor,
            StopKind::OnePathThrough,
            StopKind::Heart,
            StopKind::OutsideWorld,
            StopKind::WhereNext
        ]
    );
    assert!(b.tour.iter().all(|s| s.missing.is_none()));
    assert_eq!(
        b.tour[2].sentences[0].text,
        "app/src/main.rs uses 2 files directly, in 2 parts of the repository."
    );
    assert_eq!(
        b.tour[3].sentences[0].text,
        "5 files depend on util/src/lib.rs, directly or through others."
    );
}

#[test]
fn the_rich_briefing_is_the_same_at_any_thread_count() {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    let (_t1, _r1, s1) = rich(1);
    let (_t4, _r4, s4) = rich(4);
    let a = briefing(&s1).unwrap().to_json();
    let b = briefing(&s4).unwrap().to_json();
    // The roots differ only by the temporary folder, which is not in the
    // output; node ids come from paths, so they match.
    assert_eq!(a, b);
}

/// A folder with no manifest and no git: two root files in a cycle.
#[test]
fn a_flat_folder_without_git_says_what_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("flat");
    put(&root, "a.rs", "fn a() {}\n");
    put(&root, "b.rs", "fn b() {}\n");
    let mut store = cold(&root, 2, false);
    add_edges(
        &mut store,
        &[
            ("a.rs", "b.rs", EdgeKind::Imports, Confidence::Resolved),
            ("b.rs", "a.rs", EdgeKind::Imports, Confidence::Resolved),
        ],
    );
    history(&root, &mut store, 2);
    let b = briefing(&store).unwrap();
    check_traceable(&store, &b);
    let missing: Vec<MissingKind> = b.missing.iter().map(|m| m.what).collect();
    assert_eq!(missing, [MissingKind::Git]);
    assert_eq!(b.short, [RowKind::Parts]);
    let row = |k: RowKind| b.rows.iter().find(|r| r.kind == k).unwrap();
    assert_eq!(
        row(RowKind::Parts).sentences[0].text,
        "2 files, with no package manifest."
    );
    assert_eq!(
        row(RowKind::WatchOut).sentences[0].text,
        "2 files across 2 parts of the repository depend on each other in a loop."
    );
    for (k, m) in [
        (RowKind::WhatThisIs, MissingKind::Readme),
        (RowKind::FrontDoor, MissingKind::FrontDoor),
        (RowKind::OutsideWorld, MissingKind::Packages),
        (RowKind::WhereTheActionIs, MissingKind::Git),
        (RowKind::WhoToAsk, MissingKind::Git),
        (RowKind::BigPicture, MissingKind::Docs),
    ] {
        assert_eq!(row(k).missing.as_ref().map(|x| x.what), Some(m), "{k:?}");
    }
}

/// One crate whose program uses nothing, and no history stored.
fn lonely() -> (tempfile::TempDir, Store) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lonely");
    put(&root, "Cargo.toml", "[package]\nname = \"lonely\"\n");
    put(&root, "src/main.rs", "fn main() {}\n");
    put(&root, "src/x.rs", "fn x() {}\n");
    put(&root, "plugin/Cargo.toml", "[package]\nname = \"plugin\"\n");
    put(&root, "plugin/src/lib.rs", "pub fn p() {}\n");
    let mut store = cold(&root, 2, false);
    add_edges(
        &mut store,
        &[(
            "src/x.rs",
            "src/main.rs",
            EdgeKind::Calls,
            Confidence::Resolved,
        )],
    );
    (tmp, store)
}

#[test]
fn a_program_that_uses_nothing_and_one_unit() {
    let (_tmp, store) = lonely();
    let b = briefing(&store).unwrap();
    check_traceable(&store, &b);
    assert_eq!(
        b.tour[2].sentences[0].text,
        "src/main.rs uses no other file directly."
    );
    let row = |k: RowKind| b.rows.iter().find(|r| r.kind == k).unwrap();
    assert_eq!(
        row(RowKind::WatchOut).sentences[0].text,
        "No files depend on each other in a loop."
    );
    assert_eq!(
        row(RowKind::Boundaries).sentences[0].text,
        "No one-way boundary between units was found."
    );
    assert_eq!(
        row(RowKind::Parts).sentences[0].text,
        "5 files in 2 crates."
    );
    assert_eq!(
        b.tour[0].sentences[0].text,
        "lonely holds 1 unit; the largest is plugin, with 2 files."
    );
    assert_eq!(b.missing[0].what, MissingKind::History);
}

#[test]
fn an_empty_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("empty");
    std::fs::create_dir_all(&root).unwrap();
    let store = cold(&root, 1, false);
    let b = briefing(&store).unwrap();
    check_traceable(&store, &b);
    assert!(b.short.is_empty());
    // Nothing to point at: no tour at all (#579).
    assert!(b.tour.is_empty(), "{:?}", b.tour);
    let parts = b.rows.iter().find(|r| r.kind == RowKind::Parts).unwrap();
    assert_eq!(
        parts.missing.as_ref().map(|m| m.what),
        Some(MissingKind::Files)
    );
    assert!(b.to_json().contains("\"tour\": []"));
}

#[test]
fn files_only_at_the_root_still_have_a_city() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("flat");
    put(&root, "main.py", "import util\n");
    put(&root, "util.py", "def f():\n    pass\n");
    let store = cold(&root, 1, false);
    let b = briefing(&store).unwrap();
    check_traceable(&store, &b);
    let stops: Vec<StopKind> = b.tour.iter().map(|s| s.kind).collect();
    assert_eq!(stops, [StopKind::City, StopKind::WhereNext]);
    let city: Vec<&str> = b.tour[0].camera.iter().map(|n| n.path.as_str()).collect();
    assert_eq!(city, ["main.py", "util.py"]);
    assert_eq!(b.tour[0].sentences.len(), 1);
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("nonexistent");
    let file = tmp.path().join("a.txt");
    std::fs::write(&file, "not an index\n").unwrap();
    let empty = tmp.path().join("empty.sqlite");
    std::fs::write(&empty, "").unwrap();
    let invalid = |r: atlas_core::Result<()>| match r {
        Err(atlas_core::AtlasError::Invalid(m)) => {
            assert!(!m.contains('\n'), "{m}");
            m
        }
        other => panic!("expected an Invalid error, got {other:?}"),
    };
    assert!(check_folder(tmp.path()).is_ok());
    assert!(invalid(check_folder(&missing)).contains("nonexistent"));
    assert!(invalid(check_folder(&file)).ends_with("not a folder"));
    assert!(invalid(open_store(&missing).map(|_| ())).contains("nonexistent"));
    assert!(invalid(open_store(tmp.path()).map(|_| ())).ends_with("not a file"));
    assert!(invalid(open_store(&file).map(|_| ())).ends_with("not an Atlas index"));
    assert!(invalid(open_store(&empty).map(|_| ())).ends_with("not an Atlas index"));
    // A real store opens and gives a briefing.
    let root = tmp.path().join("one");
    put(&root, "a.rs", "fn a() {}\n");
    let path = tmp.path().join("index.sqlite");
    {
        let mut store = Store::create(&path).unwrap();
        index_cold(
            &IndexOptions {
                threads: 1,
                ..IndexOptions::new(&root)
            },
            &mut store,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
    }
    let b = briefing(&open_store(&path).unwrap()).unwrap();
    check_tour(&b);
}

/// Every template is used by one of the briefings above, so no template
/// sits untested.
#[test]
fn every_template_is_exercised() {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    let mut used = BTreeSet::new();
    let (_a, s) = fixture(2);
    used.extend(templates_of(&briefing(&s).unwrap()));
    let (_b, _r, s) = rich(2);
    used.extend(templates_of(&briefing(&s).unwrap()));
    let (_c, s) = lonely();
    used.extend(templates_of(&briefing(&s).unwrap()));
    let tmp = tempfile::tempdir().unwrap();
    let flat = tmp.path().join("flat");
    put(&flat, "a.rs", "fn a() {}\n");
    put(&flat, "b.rs", "fn b() {}\n");
    let mut s = cold(&flat, 1, false);
    add_edges(
        &mut s,
        &[
            ("a.rs", "b.rs", EdgeKind::Imports, Confidence::Resolved),
            ("b.rs", "a.rs", EdgeKind::Imports, Confidence::Resolved),
        ],
    );
    history(&flat, &mut s, 1);
    used.extend(templates_of(&briefing(&s).unwrap()));
    let empty = tmp.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    used.extend(templates_of(&briefing(&cold(&empty, 1, false)).unwrap()));
    let nolinks = tmp.path().join("nolinks");
    copy_tree(&repo_root().join("testdata/fixture-repo"), &nolinks);
    used.extend(templates_of(&briefing(&cold(&nolinks, 1, false)).unwrap()));
    let all: BTreeSet<String> = Template::ALL.iter().map(|t| format!("{t:?}")).collect();
    let unused: Vec<&String> = all.difference(&used).collect();
    assert!(unused.is_empty(), "templates no test produced: {unused:?}");
}

/// Time to build the briefing on a synthetic graph (no files to read, no
/// history). Report numbers only.
#[test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
fn measure_synthetic() {
    for files in [100_000u32, 1_000_000] {
        let g = atlas_graph::synth::synth_graph(files, 1);
        let read = |_: &RepoPath| None;
        let none = HistoryInput::NotStored;
        let inputs = BriefingInputs {
            graph: &g,
            read: &read,
            history: &none,
        };
        let _ = build_briefing(&inputs);
        let mut times = Vec::new();
        let mut json = String::new();
        for _ in 0..3 {
            let t = Instant::now();
            let b = build_briefing(&inputs);
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            json = b.to_json();
        }
        times.sort_by(f64::total_cmp);
        println!(
            "briefing on {files} synthetic files: median {:.0} ms (min {:.0}, max {:.0}), {} bytes of JSON",
            times[1],
            times[0],
            times[2],
            json.len()
        );
    }
}
