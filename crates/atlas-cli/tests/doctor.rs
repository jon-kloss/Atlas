//! `atlas doctor`: every section, text and JSON, against temporary caches.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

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
    let cache = tmp.path().join("cache");
    Env {
        _tmp: tmp,
        repo,
        cache,
    }
}

fn index(e: &Env) -> Value {
    let out = atlas()
        .args(["index", "--json", "--cache-dir"])
        .arg(&e.cache)
        .arg(&e.repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn doctor(e: &Env, extra: &[&str]) -> Output {
    atlas()
        .arg("doctor")
        .arg(&e.repo)
        .arg("--cache-dir")
        .arg(&e.cache)
        .args(extra)
        .output()
        .unwrap()
}

fn doctor_json(e: &Env) -> Value {
    let out = doctor(e, &["--json"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(text.trim_end()).expect("one JSON object")
}

fn index_file(e: &Env) -> PathBuf {
    let canon = fs::canonicalize(&e.repo).unwrap();
    atlas_graph::location::index_path(&atlas_graph::location::repo_dir(&e.cache, &canon))
}

#[test]
fn prints_every_section_and_exits_zero_with_nothing_set_up() {
    let e = env();
    let out = doctor(&e, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for title in ["Graphics", "Index", "Grammars", "Editors", "Window layout"] {
        assert!(text.contains(title), "{title}\n{text}");
    }
    assert!(text.contains("state: missing"), "{text}");
    assert!(
        text.contains("not available: the app has not run on this machine"),
        "{text}"
    );
}

#[test]
fn index_section_matches_atlas_index_json() {
    let e = env();
    let built = index(&e);
    let j = doctor_json(&e);
    let ix = &j["index"];
    assert_eq!(ix["state"], "current");
    assert_eq!(ix["files"], built["files"]);
    assert_eq!(ix["symbols"], built["symbols"]);
    assert!(ix["index_bytes"].as_u64().unwrap() > 0);
    assert_eq!(
        ix["schema_version"],
        atlas_graph::schema::SCHEMA_VERSION.to_string()
    );
    assert_eq!(ix["writer_active"], false);
    assert_eq!(ix["source_bytes"], built["source_bytes"]);
}

#[test]
fn doctor_does_not_change_the_index() {
    let e = env();
    index(&e);
    let dir = index_file(&e).parent().unwrap().to_path_buf();
    let snap = |d: &Path| {
        let mut v: Vec<_> = fs::read_dir(d)
            .unwrap()
            .map(|f| {
                let f = f.unwrap();
                (f.file_name(), f.metadata().unwrap().len())
            })
            .collect();
        v.sort();
        v
    };
    let before = snap(&dir);
    doctor_json(&e);
    assert_eq!(snap(&dir), before);
}

/// Names and bytes of every file in a folder.
fn snapshot(d: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut v: Vec<_> = fs::read_dir(d)
        .unwrap()
        .filter_map(|f| {
            let f = f.unwrap();
            f.path()
                .is_file()
                .then(|| (f.file_name(), fs::read(f.path()).unwrap()))
        })
        .collect();
    v.sort();
    v
}

#[test]
fn doctor_leaves_the_cache_folder_unchanged_and_reports_the_file_size() {
    let e = env();
    index(&e);
    let file = index_file(&e);
    let dir = file.parent().unwrap().to_path_buf();
    // Healthy index, then a truncated one, then random bytes.
    let healthy = fs::read(&file).unwrap();
    let mut cases = vec![healthy.clone()];
    cases.push(healthy[..healthy.len().min(50_000) / 2].to_vec());
    cases.push(
        (0..4096u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
            .collect(),
    );
    for bytes in cases {
        for suffix in ["-wal", "-shm"] {
            let mut n = file.as_os_str().to_owned();
            n.push(suffix);
            let _ = fs::remove_file(n);
        }
        fs::write(&file, &bytes).unwrap();
        let before = snapshot(&dir);
        let j = doctor_json(&e);
        assert_eq!(snapshot(&dir), before, "doctor changed the cache folder");
        assert_eq!(j["index"]["index_bytes"], bytes.len() as u64);
    }
}

#[test]
fn doctor_exits_quietly_when_stdout_is_closed() {
    let e = env();
    index(&e);
    // Stdout closed before the process starts, so no race with the write.
    let out = Command::new("sh")
        .arg("-c")
        .arg("exec \"$0\" doctor \"$1\" --cache-dir \"$2\" --json >&-")
        .arg(env!("CARGO_BIN_EXE_atlas"))
        .arg(&e.repo)
        .arg(&e.cache)
        .output()
        .unwrap();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn wrong_version_and_damaged_indexes_are_named() {
    let e = env();
    index(&e);
    {
        let conn = rusqlite::Connection::open(index_file(&e)).unwrap();
        conn.execute(
            "UPDATE meta SET value = '9999' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
    }
    let j = doctor_json(&e);
    assert_eq!(j["index"]["state"], "wrong-version");
    assert!(j["index"]["detail"].as_str().unwrap().contains("9999"));

    fs::write(index_file(&e), b"this is not a database at all").unwrap();
    let j = doctor_json(&e);
    assert_eq!(j["index"]["state"], "damaged");
    // Doctor changed nothing about the damaged file.
    assert_eq!(
        fs::read(index_file(&e)).unwrap(),
        b"this is not a database at all"
    );
}

#[test]
fn a_folder_that_is_not_a_folder_is_not_available_not_an_error() {
    let e = env();
    let out = atlas()
        .args(["doctor", "--json", "--cache-dir"])
        .arg(&e.cache)
        .arg(e.repo.join("nope"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let j: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(j["index"]["available"], false);
}

/// The version of crate `name` in the workspace's Cargo.lock.
fn locked_version(lock: &str, name: &str) -> String {
    let needle = format!("name = \"{name}\"\nversion = \"");
    let at = lock
        .find(&needle)
        .unwrap_or_else(|| panic!("{name} not locked"))
        + needle.len();
    lock[at..].split('"').next().unwrap().to_owned()
}

#[test]
fn grammar_table_matches_cargo_lock() {
    let e = env();
    let lock = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"))
        .unwrap()
        .replace("\r\n", "\n");
    let j = doctor_json(&e);
    let list = j["grammars"]["grammars"].as_array().unwrap();
    let names: Vec<&str> = list
        .iter()
        .map(|g| g["language"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["TypeScript", "TSX", "JavaScript", "Python", "Rust", "C"]
    );
    for g in list {
        let krate = g["crate"].as_str().unwrap();
        assert_eq!(
            g["version"].as_str().unwrap(),
            locked_version(&lock, krate),
            "{krate}"
        );
        assert!(g["abi"].as_u64().unwrap() >= 13, "{g}");
    }
    assert_eq!(
        j["grammars"]["tree_sitter"].as_str().unwrap(),
        locked_version(&lock, "tree-sitter")
    );
}

#[test]
fn layout_is_read_from_the_file_the_app_saves() {
    let e = env();
    fs::create_dir_all(&e.cache).unwrap();
    fs::write(
        e.cache.join("layout.json"),
        r#"{"layout":"docked","reason":"self-test-failed","detail":"web layer not seen","atlas_version":"1.2.3"}"#,
    )
    .unwrap();
    let j = doctor_json(&e);
    assert_eq!(j["layout"]["layout"], "docked");
    assert_eq!(j["layout"]["reason"], "self-test-failed");
    let text = String::from_utf8(doctor(&e, &[]).stdout).unwrap();
    assert!(
        text.contains("docked (reason: self-test-failed: web layer not seen)"),
        "{text}"
    );

    fs::write(e.cache.join("layout.json"), "{ nope").unwrap();
    let j = doctor_json(&e);
    assert_eq!(j["layout"]["available"], false);
}

#[test]
fn json_has_all_sections_and_no_host_or_user_names() {
    let e = env();
    let j = doctor_json(&e);
    for k in [
        "gpu",
        "index",
        "grammars",
        "editors",
        "layout",
        "atlas_version",
        "os",
    ] {
        assert!(j.get(k).is_some(), "{k}");
    }
    let text = serde_json::to_string(&j).unwrap();
    for var in ["USER", "USERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(var)
            && v.len() > 3
        {
            assert!(!text.contains(&v), "{var} leaked");
        }
    }
}

#[test]
fn parse_problems_are_named_by_kind_and_agree_with_index() {
    let e = env();
    // A known language with no grammar is a parse problem (SDD 17.3) but not
    // a syntax error: doctor and `atlas index` must say which is which.
    fs::write(e.repo.join("src/main.go"), "package main\nfunc main() {}\n").unwrap();
    let idx = index(&e);
    let d = doctor_json(&e);
    let sections = &d["index"];
    assert_eq!(sections["parse_problems"], idx["problem_files"]);
    assert_eq!(
        sections["files_with_syntax_errors"],
        idx["files_with_errors"]
    );
    assert_eq!(sections["files_with_syntax_errors"], 0);
    assert_eq!(sections["parse_problems"], 1);
    assert_eq!(sections["parse_problems_by_kind"]["no grammar"], 1);
    let text = String::from_utf8(doctor(&e, &[]).stdout).unwrap();
    assert!(
        text.contains(
            "files with parse problems (any kind, not only syntax errors): 1 (no grammar 1)"
        ),
        "{text}"
    );
}

#[test]
fn index_size_leaves_out_the_parse_cache_and_shows_it_apart() {
    let e = env();
    let idx = index(&e);
    let d = doctor_json(&e);
    let s = &d["index"];
    assert_eq!(s["parse_cache_bytes"], idx["parse_cache_bytes"]);
    assert_eq!(
        s["index_bytes_without_parse_cache"],
        idx["index_bytes_without_parse_cache"]
    );
    // Under 100 MB of source the budget is an absolute ceiling (decision 0041).
    assert_eq!(s["within_budget"], true);
    let text = String::from_utf8(doctor(&e, &[]).stdout).unwrap();
    assert!(
        text.contains("without the parse cache, parse cache"),
        "{text}"
    );
    assert!(text.contains("the budget is"), "{text}");
}

#[test]
fn adapter_validation_identifies_the_rule_without_host_paths_or_source() {
    let e = env();
    let dir = e.repo.join(".atlas/adapters");
    fs::create_dir_all(&dir).unwrap();
    let manifest = r#"
        [adapter]
        name = "board"
        language = "typescript"
        detect = { import = "board" }
        [[entry_point]]
        kind = "http_route"
        query = "routes.scm"
    "#;
    fs::write(dir.join("board.toml"), manifest).unwrap();
    fs::write(dir.join("routes.scm"), "(PRIVATE").unwrap();
    let report = doctor_json(&e);
    let section = &report["framework_adapters"];
    let issues = section["diagnostics"].as_array().unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0]["origin"], "project");
    assert_eq!(issues[0]["file"], "board.toml");
    let message = issues[0]["message"].as_str().unwrap();
    assert!(message.starts_with("entry_point[0] routes.scm:1:"));
    assert!(!message.contains("PRIVATE"));
    assert!(!message.contains(e.repo.to_str().unwrap()));
    assert!(
        section["enabled"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| { a["origin"] == "built-in" && a["file"] == "express.toml" })
    );
    let text = String::from_utf8(doctor(&e, &[]).stdout).unwrap();
    assert!(text.contains(&format!("project board.toml: {message}")));
    assert!(!text.contains("PRIVATE"));
    assert!(!e.cache.exists());
}

#[cfg(unix)]
#[test]
fn framework_validation_follows_the_selected_root_only() {
    let mut e = env();
    let rules = e.repo.join(".atlas/adapters");
    fs::create_dir_all(&rules).unwrap();
    fs::write(rules.join("broken.toml"), "[").unwrap();
    let direct = doctor_json(&e);
    let alias = e._tmp.path().join("alias");
    std::os::unix::fs::symlink(&e.repo, &alias).unwrap();
    e.repo = alias;
    let via_alias = doctor_json(&e);
    assert_eq!(
        via_alias["framework_adapters"],
        direct["framework_adapters"]
    );
    assert_eq!(
        via_alias["framework_adapters"]["diagnostics"][0]["file"],
        "broken.toml"
    );
}

#[test]
fn doctor_identifies_missing_http_bindings_without_disabling_siblings() {
    let e = env();
    let dir = e.repo.join(".atlas/adapters");
    fs::create_dir_all(&dir).unwrap();
    let manifest = r#"
        [adapter]
        name = "board"
        language = "typescript"
        detect = { import = "board" }
        [[entry_point]]
        kind = "http_route"
        query = "valid.scm"
        [[entry_point]]
        kind = "http_route"
        query = "partial.scm"
    "#;
    fs::write(dir.join("board.toml"), manifest).unwrap();
    let query = include_str!("../../../docs/project-adapters.md")
        .split_once("```scheme\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    fs::write(dir.join("valid.scm"), query).unwrap();
    let partial = format!(
        "{}\n{}",
        query.replace("@name", ""),
        query.replace("@target", "")
    );
    fs::write(dir.join("partial.scm"), partial).unwrap();
    let report = doctor_json(&e);
    let section = &report["framework_adapters"];
    assert!(
        section["enabled"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["file"] == "board.toml")
    );
    let issues = section["diagnostics"].as_array().unwrap();
    assert_eq!(issues.len(), 2);
    let text = String::from_utf8(doctor(&e, &[]).stdout).unwrap();
    for (i, capture) in ["@name", "@target"].into_iter().enumerate() {
        let message = issues[i]["message"].as_str().unwrap();
        assert_eq!(issues[i]["file"], "board.toml");
        assert!(message.starts_with(&format!("entry_point[1] partial.scm pattern {i} ")));
        assert!(message.ends_with(capture));
        assert!(text.contains(&format!("project board.toml: {message}")));
    }
}
