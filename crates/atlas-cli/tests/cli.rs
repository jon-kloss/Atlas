//! End-to-end tests of the built binary against temporary repositories and a
//! temporary cache.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use atlas_graph::session::{Role, Session};

fn atlas() -> Command {
    Command::new(env!("CARGO_BIN_EXE_atlas"))
}

struct Env {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    cache: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn a() {}\npub fn b() {}\n").unwrap();
    fs::write(repo.join("src/util.rs"), "pub struct S;\n").unwrap();
    fs::write(repo.join("README.md"), "hello\n").unwrap();
    let cache = tmp.path().join("cache");
    Env {
        _tmp: tmp,
        repo,
        cache,
    }
}

fn index(e: &Env, extra: &[&str]) -> Output {
    atlas()
        .arg("index")
        .arg(&e.repo)
        .arg("--cache-dir")
        .arg(&e.cache)
        .args(extra)
        .output()
        .unwrap()
}

fn json(out: &Output) -> serde_json::Value {
    let text = String::from_utf8(out.stdout.clone()).unwrap();
    serde_json::from_str(text.trim_end()).expect("stdout is one JSON object")
}

fn listing(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in fs::read_dir(&d).unwrap() {
            let p = entry.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            out.push((p.clone(), m.modified().unwrap(), m.len()));
            if m.is_dir() {
                stack.push(p);
            }
        }
    }
    out.sort();
    out
}

fn index_file(e: &Env) -> PathBuf {
    let canon = fs::canonicalize(&e.repo).unwrap();
    atlas_graph::location::index_path(&atlas_graph::location::repo_dir(&e.cache, &canon))
}

#[test]
fn fresh_index_exits_zero_with_known_counts() {
    let e = env();
    let out = index(&e, &["--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let j = json(&out);
    assert_eq!(j["files"], 4);
    assert_eq!(j["units"], 1);
    assert_eq!(j["files_parsed"], 2);
    assert!(j["symbols"].as_u64().unwrap() >= 3);
    assert_eq!(j["rebuilt"], false);
    // Decision 0041: the parse cache apart, and the index without it.
    let total = j["index_bytes"].as_u64().unwrap();
    let cache = j["parse_cache_bytes"].as_u64().unwrap();
    assert!(cache > 0 && cache < total, "{cache} of {total}");
    assert_eq!(j["index_bytes_without_parse_cache"], total - cache);
    assert!(index_file(&e).is_file());
    // The one place the index path is named: the cache folder.
    assert!(
        j["index"]
            .as_str()
            .unwrap()
            .starts_with(e.cache.to_str().unwrap())
    );
}

#[test]
fn second_run_same_counts_and_rebuild_replaces() {
    let e = env();
    let first = json(&index(&e, &["--json"]));
    let second_out = index(&e, &["--json"]);
    assert_eq!(second_out.status.code(), Some(0));
    let second = json(&second_out);
    for k in ["files", "units", "modules", "symbols", "files_parsed"] {
        assert_eq!(first[k], second[k], "{k}");
    }
    assert_eq!(second["added"], 0);
    let rebuilt = index(&e, &["--json", "--rebuild"]);
    assert_eq!(rebuilt.status.code(), Some(0));
    let r = json(&rebuilt);
    assert_eq!(r["rebuilt"], true);
    assert_eq!(r["symbols"], first["symbols"]);
    let dir = index_file(&e).parent().unwrap().to_path_buf();
    assert!(!dir.join("index.building.sqlite").exists());
}

#[test]
fn json_is_exactly_one_object_and_quiet_prints_nothing() {
    let e = env();
    let out = index(&e, &["--json"]);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(text.starts_with('{'));
    let quiet = index(&e, &["--quiet"]);
    assert!(quiet.stderr.is_empty(), "{:?}", quiet.stderr);
    assert!(quiet.status.success());
    assert!(quiet.stdout.is_empty(), "{:?}", quiet.stdout);
}

#[test]
fn threads_zero_is_a_usage_error() {
    let e = env();
    let out = index(&e, &["--threads", "0"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("at least 1"));
}

#[test]
fn second_writer_exits_three_and_changes_nothing() {
    let e = env();
    assert!(index(&e, &[]).status.success());
    let canon = fs::canonicalize(&e.repo).unwrap();
    let dir = atlas_graph::location::repo_dir(&e.cache, &canon);
    let holder = Session::open(&dir).unwrap();
    assert_eq!(holder.role, Role::Writer);
    let before = listing(&e.cache);
    let out = index(&e, &[]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("another Atlas process"), "{err}");
    assert_eq!(before, listing(&e.cache));
}

#[test]
fn usage_errors_exit_two_with_one_line() {
    let e = env();
    let cache = e.cache.to_str().unwrap();
    let missing = e.repo.join("nope");
    let file = e.repo.join("README.md");
    let cases: Vec<Vec<String>> = vec![
        vec![
            "index".into(),
            missing.to_str().unwrap().into(),
            "--cache-dir".into(),
            cache.into(),
        ],
        vec![
            "index".into(),
            file.to_str().unwrap().into(),
            "--cache-dir".into(),
            cache.into(),
        ],
        vec![
            "index".into(),
            e.repo.to_str().unwrap().into(),
            "--threads".into(),
            "100000".into(),
            "--cache-dir".into(),
            cache.into(),
        ],
    ];
    for args in cases {
        let out = atlas().args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(err.trim_end().lines().count(), 1, "{err}");
    }
    assert!(!e.cache.exists());
}

#[test]
fn other_schema_version_is_rebuilt_and_said() {
    let e = env();
    assert!(index(&e, &[]).status.success());
    {
        let conn = rusqlite::Connection::open(index_file(&e)).unwrap();
        conn.execute(
            "UPDATE meta SET value = '9999' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    }
    let out = index(&e, &["--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let j = json(&out);
    assert_eq!(j["rebuilt"], true);
    assert!(j["rebuild_reason"].as_str().unwrap().contains("9999"));
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("rebuilding")
    );
    let again = json(&index(&e, &["--json"]));
    assert_eq!(again["rebuilt"], false);
}

#[test]
fn nothing_under_the_repository_changes() {
    let e = env();
    let before = listing(&e.repo);
    assert!(index(&e, &[]).status.success());
    assert!(index(&e, &["--rebuild"]).status.success());
    assert_eq!(before, listing(&e.repo));
}

#[test]
fn dump_is_written_and_identical_across_runs() {
    let e = env();
    let a = e.cache.parent().unwrap().join("a.txt");
    let b = e.cache.parent().unwrap().join("b.txt");
    assert!(index(&e, &["--dump", a.to_str().unwrap()]).status.success());
    assert!(
        index(&e, &["--rebuild", "--dump", b.to_str().unwrap()])
            .status
            .success()
    );
    let (ta, tb) = (
        fs::read_to_string(&a).unwrap(),
        fs::read_to_string(&b).unwrap(),
    );
    assert!(!ta.is_empty());
    assert_eq!(ta, tb);
}

#[test]
#[cfg(unix)]
fn control_characters_in_paths_are_not_printed_raw() {
    let e = env();
    let odd = e.repo.parent().unwrap().join("re\u{1b}[31mpo");
    fs::rename(&e.repo, &odd).unwrap();
    let out = atlas()
        .arg("index")
        .arg(&odd)
        .arg("--cache-dir")
        .arg(&e.cache)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!String::from_utf8(out.stdout).unwrap().contains('\u{1b}'));
}

#[test]
fn help_lists_only_working_commands() {
    let out = atlas().arg("--help").output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("index") && text.contains("query"));
    for other in ["diff", "snapshot", "mcp"] {
        assert!(!text.contains(other), "{other}");
    }
}

#[test]
fn golden_write_check_and_mismatch() {
    let e = env();
    let golden = e.repo.parent().unwrap().join("golden");
    let g = golden.to_str().unwrap();
    let w = index(
        &e,
        &["--write-golden", "demo", "--golden-dir", g, "--quiet"],
    );
    assert_eq!(w.status.code(), Some(0), "{w:?}");
    assert!(golden.join("demo.summary.toml").exists());
    assert!(golden.join("demo.sample.txt").exists());
    assert!(golden.join("demo.files.txt").exists());
    let ok = index(
        &e,
        &["--check-golden", "demo", "--golden-dir", g, "--quiet"],
    );
    assert_eq!(ok.status.code(), Some(0), "{ok:?}");
    assert!(String::from_utf8_lossy(&ok.stdout).contains("match"));

    fs::write(
        e.repo.join("src/lib.rs"),
        "pub fn a() {}\npub fn renamed() {}\n",
    )
    .unwrap();
    let bad = index(
        &e,
        &["--check-golden", "demo", "--golden-dir", g, "--quiet"],
    );
    assert_eq!(bad.status.code(), Some(5), "{bad:?}");
    let out = String::from_utf8_lossy(&bad.stdout);
    assert!(
        out.contains("MISMATCH") && out.contains("src/lib.rs"),
        "{out}"
    );

    let missing = index(
        &e,
        &["--check-golden", "nope", "--golden-dir", g, "--quiet"],
    );
    assert_eq!(missing.status.code(), Some(1));
    let both = index(&e, &["--check-golden", "a", "--write-golden", "b"]);
    assert_eq!(both.status.code(), Some(2));
}

/// `--links` runs the resolve stage after the index: one text line, a
/// `links` object in JSON, edges and sites in the dump.
#[test]
fn links_reports_edges_in_text_json_and_dump() {
    let e = env();
    fs::write(
        e.repo.join("src/lib.rs"),
        "mod util;\npub fn a() -> util::S { b(); util::S }\npub fn b() {}\n",
    )
    .unwrap();
    let out = index(&e, &["--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(json(&out)["links"].is_null(), "no links without --links");

    let dump = e.repo.parent().unwrap().join("links.dump.txt");
    let out = index(&e, &["--links", "--json", "--dump", dump.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let j = json(&out);
    let l = &j["links"];
    assert_eq!(l["files"], 4);
    assert_eq!(l["files_resolved"], 2);
    assert!(l["references"].as_u64().unwrap() >= 2, "{l}");
    assert!(l["edges"].as_u64().unwrap() >= 2, "{l}");
    assert_eq!(l["edges"], l["sites"]);
    assert_eq!(l["stale"], 0);
    assert_eq!(l["manifests"], 1);
    for t in ["edge", "edge_dst", "edge_site", "ref_name", "ref_name_file"] {
        assert!(l["table_bytes"][t].as_u64().unwrap() > 0, "{t}: {l}");
    }
    assert!(l["table_bytes_pct_of_source"].as_f64().unwrap() > 0.0);
    for k in ["possible", "likely", "resolved", "exact"] {
        assert!(l["by_confidence"][k].is_u64(), "{k}");
    }
    let text = fs::read_to_string(&dump).unwrap();
    assert!(text.starts_with("atlas-graph-dump 2\n"));
    assert!(text.lines().any(|l| l.starts_with("edge ")));
    assert!(text.lines().any(|l| l.starts_with("site ")));

    // Again: same dump, nothing written, everything from the cache.
    let dump2 = e.repo.parent().unwrap().join("links2.dump.txt");
    let out = index(
        &e,
        &["--links", "--json", "--dump", dump2.to_str().unwrap()],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let l2 = &json(&out)["links"];
    assert_eq!(l2["files_written"], 0);
    assert_eq!(l2["cache_misses"], 0);
    assert_eq!(fs::read(&dump).unwrap(), fs::read(&dump2).unwrap());

    let out = index(&e, &["--links", "--threads", "1"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    let line = stdout
        .lines()
        .find(|l| l.starts_with("links:"))
        .expect("a links line");
    assert!(
        line.contains(" edges, ") && line.contains(" sites, "),
        "{line}"
    );
    assert!(
        line.contains("% resolved or better, ") && line.contains(" unresolved"),
        "{line}"
    );

    // Without --links, the earlier run's links are removed.
    let dump3 = e.repo.parent().unwrap().join("plain.dump.txt");
    let out = index(&e, &["--json", "--dump", dump3.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(json(&out)["links"].is_null());
    let text = fs::read_to_string(&dump3).unwrap();
    assert!(
        !text
            .lines()
            .any(|l| l.starts_with("edge ") || l.starts_with("site "))
    );
}

fn git(dir: &Path, args: &[&str]) {
    let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", null)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ann")
        .env("GIT_AUTHOR_EMAIL", "ann@example.com")
        .env("GIT_COMMITTER_NAME", "Ann")
        .env("GIT_COMMITTER_EMAIL", "ann@example.com")
        .output();
    match out {
        Ok(o) => assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(_) => panic!("git missing"),
    }
}

fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn history_on_a_folder_with_no_git_says_none() {
    let e = env();
    let out = index(&e, &["--json", "--history"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j = json(&out);
    assert_eq!(j["git_history"]["run"], "NoGit");
    assert_eq!(j["git_history"]["rows"], 0);
    // Without the flag there is no such key.
    let plain = json(&index(&e, &["--json"]));
    assert!(plain.get("git_history").is_none());
}

#[test]
fn history_and_blame_on_a_repository() {
    if !git_available() {
        eprintln!("skipped: the git binary is not available");
        return;
    }
    let e = env();
    git(&e.repo, &["init", "-q"]);
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-q", "-m", "one"]);
    fs::write(e.repo.join("src/util.rs"), "pub struct S;\npub struct T;\n").unwrap();
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-q", "-m", "two"]);

    let out = index(&e, &["--json", "--history", "--blame"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j = json(&out);
    let h = &j["git_history"];
    assert_eq!(h["run"], "Full");
    assert_eq!(h["commits"], 2);
    assert_eq!(h["authors"], 1);
    assert_eq!(h["complete"], true);
    assert!(h["blamed_files"].as_u64().unwrap() >= 3);

    // The dump has counts and no author names or emails.
    let dump = e.cache.join("dump.txt");
    let out = index(&e, &["--history", "--dump", dump.to_str().unwrap()]);
    assert!(out.status.success());
    let text = fs::read_to_string(&dump).unwrap();
    assert!(text.contains("history rows "), "{text}");
    assert!(text.contains("authors 1"));
    assert!(!text.contains("ann@example.com") && !text.contains("Ann"));
    let text_out = String::from_utf8(out.stdout).unwrap();
    assert!(text_out.contains("git history: up to date"), "{text_out}");
}

#[test]
fn blame_needs_history() {
    let e = env();
    let out = index(&e, &["--blame"]);
    assert_eq!(out.status.code(), Some(2));
}

/// #378: a closed output pipe ends the command quietly, with no panic message.
#[cfg(unix)]
#[test]
fn closed_stdout_does_not_panic() {
    use std::process::Stdio;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("a.rs"), "pub fn a() {}\n").unwrap();
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(["index", "--json"])
        .arg(&repo)
        .arg("--cache-dir")
        .arg(tmp.path().join("cache"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
    assert_eq!(out.status.code(), Some(141), "{err}");
}

/// #389: a stderr that cannot be written (/dev/full, every write fails) ends the command
/// quietly with 141, not a panic. Linux only; the failure is there from the first write, so no race.
#[cfg(target_os = "linux")]
#[test]
fn unwritable_stderr_does_not_panic() {
    use std::process::Stdio;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("a.rs"), "pub fn a() {}\n").unwrap();
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(["index"])
        .arg(&repo)
        .arg("--cache-dir")
        .arg(tmp.path().join("cache"))
        .stderr(Stdio::from(full))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(141));
}

// SCIP index (bug #565): what the command says about a refused or partly
// used index. The index files are the committed fixtures of atlas-resolve;
// no indexer runs.

fn scip_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../atlas-resolve/tests/fixtures/scip")
        .join(name)
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}

fn scip_repo() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("rust");
    copy_tree(&scip_fixture("rust"), &repo);
    let cache = tmp.path().join("cache");
    (tmp, repo, cache)
}

fn index_scip(repo: &Path, cache: &Path, scip: &Path) -> Output {
    atlas()
        .arg("index")
        .arg(repo)
        .arg("--cache-dir")
        .arg(cache)
        .arg("--links")
        .arg("--scip")
        .arg(scip)
        .output()
        .unwrap()
}

#[test]
fn a_refused_scip_index_says_what_is_wrong_and_what_to_do() {
    let (_tmp, repo, cache) = scip_repo();
    // Another repository's index.
    let out = index_scip(&repo, &cache, &scip_fixture("python").join("index.scip"));
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    let last = err.lines().last().unwrap();
    assert!(
        last.starts_with("atlas: the SCIP index is refused: ") && last.contains("without --scip"),
        "{err}"
    );
    for internal in ["resolve:", "invalid:", "index failed"] {
        assert!(!err.contains(internal), "{err}");
    }

    // A file that is not there.
    let out = index_scip(&repo, &cache, &repo.join("missing.scip"));
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8(out.stderr).unwrap();
    let last = err.lines().last().unwrap();
    assert!(
        last.starts_with("atlas: cannot read the SCIP index: ") && last.contains("Check the path"),
        "{err}"
    );
    assert!(
        !err.contains("invalid:") && !err.contains("resolve:"),
        "{err}"
    );
}

#[test]
fn scip_documents_that_gave_no_edge_are_not_called_used() {
    let (_tmp, repo, cache) = scip_repo();
    let out = index_scip(&repo, &cache, &repo.join("index.scip"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("scip:        3 of 3 documents gave exact edges"),
        "{text}"
    );

    // One line moves down in shape.rs: its own document is stale, and the
    // document of lib.rs, whose symbols are in shape.rs, is read but ties
    // to nothing.
    let p = repo.join("src/shape.rs");
    let t = fs::read_to_string(&p).unwrap();
    fs::write(&p, format!("//\n{t}")).unwrap();
    let out = index_scip(&repo, &cache, &repo.join("index.scip"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("scip:        1 of 3 documents gave exact edges (1 exact edge)"),
        "{text}"
    );
    assert!(text.contains("1 read but gave no exact edge"), "{text}");
    assert!(
        text.contains("1 skipped because the file changed after the index was made"),
        "{text}"
    );
    assert!(!text.contains("documents used"), "{text}");
}
