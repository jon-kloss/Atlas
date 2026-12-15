//! `atlas query` end to end against a temporary repository and cache.

use std::fs;
use std::path::PathBuf;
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
    let w = |p: &str, s: &str| fs::write(repo.join(p), s).unwrap();
    w(
        "Cargo.toml",
        "[package]\nname = \"m\"\nversion = \"0.1.0\"\n",
    );
    w(
        "src/lib.rs",
        "mod a;\nmod b;\nmod c;\npub fn top() { a::alpha(); b::beta(); c::gamma(); }\n",
    );
    w("src/a.rs", "pub fn alpha() { crate::b::beta(); }\n");
    w("src/b.rs", "pub fn beta() { crate::c::gamma(); }\n");
    w(
        "src/c.rs",
        "pub fn gamma() { crate::b::beta(); }\nfn orphan() { let _f = spare; }\nfn spare() {}\n",
    );
    w("lone.py", "def _quiet():\n    pass\n");
    let cache = tmp.path().join("cache");
    Env {
        _tmp: tmp,
        repo,
        cache,
    }
}

fn index(e: &Env, links: bool) {
    let mut c = atlas();
    c.arg("index")
        .arg(&e.repo)
        .arg("--cache-dir")
        .arg(&e.cache)
        .arg("--quiet");
    if links {
        c.arg("--links");
    }
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn query(e: &Env, args: &[&str]) -> Output {
    let mut c = atlas();
    c.arg("query").args(args).arg("--cache-dir").arg(&e.cache);
    // The folder is the last positional; flags may follow it.
    c.output().unwrap()
}

fn q(e: &Env, tool: &str, args: &[&str]) -> Value {
    let repo = e.repo.to_str().unwrap();
    let mut all = vec![tool];
    all.extend_from_slice(args);
    all.push(repo);
    let out = query(e, &all);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{tool}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(text.trim_end()).expect("one JSON object")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn blast_radius_answers_at_file_grain() {
    let e = env();
    index(&e, true);
    let v = q(&e, "blast-radius", &["src/b.rs"]);
    assert_eq!(v["target"], "src/b.rs");
    assert_eq!(v["grain"], "file");
    assert_eq!(v["depth"], 2);
    let files: Vec<(String, u64)> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap().into(),
                f["depth"].as_u64().unwrap(),
            )
        })
        .collect();
    // a, c and lib depend on b directly.
    assert_eq!(
        files,
        [
            ("src/a.rs".to_string(), 1),
            ("src/c.rs".to_string(), 1),
            ("src/lib.rs".to_string(), 1)
        ]
    );
    assert_eq!(v["count"], 3);
    assert_eq!(v["per_district"][0]["count"], 3);
    // Identical across runs.
    assert_eq!(v, q(&e, "blast-radius", &["src/b.rs"]));
    // A symbol answers for its file and says so; a folder stands for its files.
    let s = q(&e, "blast-radius", &["src/b.rs#beta", "--depth", "1"]);
    assert_eq!(s["symbol"], "beta");
    assert_eq!(s["grain"], "file");
    assert_eq!(s["count"], 3);
    let d = q(&e, "blast-radius", &["src"]);
    assert_eq!(d["count"], 0, "everything under src is inside the target");
}

#[test]
fn path_tries_both_directions() {
    let e = env();
    index(&e, true);
    let v = q(&e, "path", &["src/a.rs", "src/c.rs"]);
    assert_eq!(v["direction"], "from_to");
    let p: Vec<Vec<String>> = v["paths"].as_array().unwrap().iter().map(strings).collect();
    assert_eq!(p, [["src/a.rs", "src/b.rs", "src/c.rs"]]);
    let back = q(&e, "path", &["src/lib.rs", "src/a.rs"]);
    assert_eq!(back["direction"], "from_to");
    let rev = q(&e, "path", &["src/a.rs", "src/lib.rs"]);
    assert_eq!(rev["direction"], "to_from");
    let none = q(&e, "path", &["lone.py", "src/a.rs"]);
    assert_eq!(none["direction"], "none");
    assert_eq!(none["paths"].as_array().unwrap().len(), 0);
}

fn path_fails(e: &Env, args: &[&str]) -> String {
    let repo = e.repo.to_str().unwrap();
    let mut all = vec!["path"];
    all.extend_from_slice(args);
    all.push(repo);
    let out = query(e, &all);
    assert_eq!(out.status.code(), Some(2), "{args:?}");
    assert!(out.stdout.is_empty());
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn path_max_zero_means_the_default_like_the_app() {
    let e = env();
    index(&e, true);
    let v = q(&e, "path", &["src/a.rs", "src/c.rs", "--max", "0"]);
    assert_eq!(v["paths"].as_array().unwrap().len(), 1);
}

#[test]
fn path_refuses_folders_and_the_same_node() {
    let e = env();
    index(&e, true);
    let m = path_fails(&e, &["src", "src/a.rs"]);
    assert!(m.contains("folder is not supported"), "{m}");
    let m = path_fails(&e, &["src/a.rs", "src"]);
    assert!(m.contains("folder is not supported"), "{m}");
    let m = path_fails(&e, &["src/a.rs", "src/a.rs"]);
    assert!(m.contains("same node"), "{m}");
    let m = path_fails(&e, &["src/a.rs#alpha", "src/a.rs#alpha"]);
    assert!(m.contains("same node"), "{m}");
}

#[test]
fn path_takes_symbols_like_the_app() {
    let e = env();
    index(&e, true);
    // A symbol stands for its file.
    let v = q(&e, "path", &["src/a.rs#alpha", "src/c.rs#gamma"]);
    assert_eq!(v["direction"], "from_to");
    assert_eq!(v["grain"], "file");
    assert_eq!(v["paths"][0][0], "src/a.rs");
    // Two ends in one file: a direct symbol edge, else none.
    let same = q(&e, "path", &["src/c.rs#gamma", "src/c.rs#orphan"]);
    assert_eq!(same["grain"], "symbol");
    assert_eq!(same["direction"], "none");
    let m = path_fails(&e, &["src/c.rs", "src/c.rs#gamma"]);
    assert!(m.contains("name a symbol on both ends"), "{m}");
    let m = path_fails(&e, &["src/a.rs#nope", "src/c.rs"]);
    assert!(m.contains("no symbol named nope"), "{m}");
}

#[test]
fn path_carries_confidence_and_possible_flag() {
    let e = env();
    index(&e, true);
    let v = q(&e, "path", &["src/a.rs", "src/c.rs"]);
    assert_eq!(v["include_possible"], false);
    assert_eq!(v["links"][0].as_array().unwrap().len(), 2);
    assert!(v["weakest"][0].is_string());
    let w = q(&e, "path", &["src/a.rs", "src/c.rs", "--possible"]);
    assert_eq!(w["include_possible"], true);
    assert_eq!(w["paths"], v["paths"]);
}

#[test]
fn path_help_describes_its_ends() {
    let out = Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(["query", "path", "--help"])
        .output()
        .unwrap();
    let h = String::from_utf8(out.stdout).unwrap();
    assert!(
        h.contains("--possible") && h.contains("path#symbol") && h.contains("folder"),
        "{h}"
    );
}

#[test]
fn cycles_lists_the_cycle() {
    let e = env();
    index(&e, true);
    let v = q(&e, "cycles", &[]);
    let c = &v["cycles"].as_array().unwrap();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["size"], 2);
    assert_eq!(strings(&c[0]["members"]), ["src/b.rs", "src/c.rs"]);
    assert_eq!(
        strings(&c[0]["loop"]),
        ["src/b.rs", "src/c.rs"],
        "each depends on the next"
    );
    assert_eq!(v, q(&e, "cycles", &[]));
    assert_eq!(
        q(&e, "cycles", &["--modules"])["cycles"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn unused_is_provisional_and_sorted() {
    let e = env();
    index(&e, true);
    let v = q(&e, "unused", &[]);
    assert_eq!(v["provisional"], true);
    assert!(v["note"].as_str().unwrap().contains("Provisional"));
    assert_eq!(v["files"][0]["path"], "lone.py");
    assert_eq!(v["files"][0]["level"], "unused");
    assert_eq!(v["files"][0]["lines"], 2);
    // Not asked for: no list, which would read as "none" (#481), only counts.
    assert!(v.get("symbols").is_none(), "{v}");
    assert_eq!(v["unused_symbols"], 2);
    // `spare` is only named as a value: possibly unused (bug #395).
    assert_eq!(v["possibly_unused_symbols"], 1);
    let s = q(&e, "unused", &["--symbols", "--include-possible"]);
    let names: Vec<&str> = s["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap())
        .collect();
    // Private and uncalled in Python and in Rust; the called and the public
    // functions are not listed.
    assert_eq!(names, ["_quiet", "orphan", "spare"]);
    assert_eq!(s["symbols"][0]["line"], 1);
    assert_eq!(s["symbols"][1]["path"], "src/c.rs");
    assert_eq!(s, q(&e, "unused", &["--symbols", "--include-possible"]));
}

/// Bug #548: `--include-possible` widens the levels listed, `--symbols`
/// adds the symbol list; alone, the flag lists possibly unused files only,
/// and its help says so.
#[test]
fn include_possible_needs_symbols_for_the_symbol_list() {
    let e = env();
    index(&e, true);
    let v = q(&e, "unused", &["--include-possible"]);
    assert!(v.get("symbols").is_none(), "{v}");
    assert_eq!(v["possibly_unused_symbols"], 1);
    let out = atlas()
        .args(["query", "unused", "--help"])
        .output()
        .unwrap();
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.contains("symbols too with `--symbols`"), "{help}");
}

#[test]
fn unused_symbol_counts_match_the_list() {
    let e = env();
    index(&e, true);
    for possible in [false, true] {
        let mut args = vec!["--symbols"];
        if possible {
            args.push("--include-possible");
        }
        let s = q(&e, "unused", &args);
        let list = s["symbols"].as_array().unwrap();
        let of = |l: &str| list.iter().filter(|x| x["level"] == l).count() as u64;
        assert_eq!(s["unused_symbols"].as_u64(), Some(of("unused")), "{s}");
        if possible {
            assert_eq!(
                s["possibly_unused_symbols"].as_u64(),
                Some(of("possibly_unused")),
                "{s}"
            );
            assert_eq!(
                s["unused_symbols"].as_u64().unwrap()
                    + s["possibly_unused_symbols"].as_u64().unwrap(),
                list.len() as u64
            );
        }
        // The counts do not depend on the flags.
        let bare = q(&e, "unused", &[]);
        assert_eq!(bare["unused_symbols"], s["unused_symbols"]);
        assert_eq!(
            bare["possibly_unused_symbols"],
            s["possibly_unused_symbols"]
        );
    }
}

#[test]
fn landmarks_lists_files_by_reach() {
    let e = env();
    index(&e, true);
    let v = q(&e, "landmarks", &[]);
    let l = v["landmarks"].as_array().unwrap();
    assert!(l.len() <= 10 && !l.is_empty());
    // b and c are reached through each other and by lib and a.
    assert_eq!(l[0]["reach"], 3);
    assert_eq!(l[0]["path"], "src/b.rs");
    assert_eq!(l[1]["path"], "src/c.rs");
}

#[test]
fn a_missing_index_or_missing_links_exits_one() {
    let e = env();
    let repo = e.repo.to_str().unwrap();
    for tool in ["landmarks", "cycles", "unused"] {
        let out = query(&e, &[tool, repo]);
        assert_eq!(out.status.code(), Some(1), "{tool}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("no index"), "{err}");
        assert!(out.stdout.is_empty());
    }
    index(&e, false);
    let out = query(&e, &["landmarks", repo]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no links"));
    let out = query(&e, &["blast-radius", "src/a.rs", repo]);
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn bad_targets_exit_two() {
    let e = env();
    index(&e, true);
    let repo = e.repo.to_str().unwrap();
    for args in [
        vec!["blast-radius", "src/nope.rs", repo],
        vec!["blast-radius", "src/a.rs#nosuch", repo],
        vec!["blast-radius", "../outside", repo],
        vec!["blast-radius", "/etc/passwd", repo],
        vec!["path", "src/a.rs", "nope", repo],
        vec!["landmarks", "/no/such/folder"],
    ] {
        let out = query(&e, &args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}

#[test]
fn index_prints_the_measure_line_and_json() {
    let e = env();
    let out = atlas()
        .args(["index", "--links", "--json", "--cache-dir"])
        .arg(&e.cache)
        .arg(&e.repo)
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["links"]["measure"]["cycles"], 1);
    assert_eq!(v["links"]["measure"]["unused_files"], 1);
    let text = atlas()
        .args(["index", "--links", "--cache-dir"])
        .arg(&e.cache)
        .arg(&e.repo)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&text.stdout).contains("measure:     1 cycles"));
}

#[test]
fn depth_zero_is_a_usage_error() {
    let e = env();
    index(&e, true);
    let repo = e.repo.to_str().unwrap();
    let out = query(&e, &["blast-radius", "src/a.rs", "--depth", "0", repo]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("at least 1"));
}

#[test]
fn symbol_messages_say_what_to_type() {
    let e = env();
    index(&e, true);
    let repo = e.repo.to_str().unwrap();
    let out = query(&e, &["blast-radius", "src/a.rs#nosuch", repo]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("no symbol named nosuch"), "{err}");
    assert!(
        err.contains("alpha") && err.contains("src/a.rs#<one of them>"),
        "{err}"
    );
    // Two functions of one name in one file.
    fs::write(
        e.repo.join("src/dup.rs"),
        "#[cfg(unix)]\npub fn same() {}\n#[cfg(not(unix))]\npub fn same() {}\n",
    )
    .unwrap();
    index(&e, true);
    let out = query(&e, &["blast-radius", "src/dup.rs#same", repo]);
    assert!(out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("2 symbols are named same"), "{err}");
    assert!(err.contains("(lines 2, 4)"), "{err}");
    assert!(err.contains("the answer is for the whole file"), "{err}");
}

#[test]
fn unused_says_when_the_symbol_count_is_capped() {
    // More than 65,535 symbols with one name and kind in one file share an
    // id, so only 65,536 are stored: the answer must say so (bug #588).
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("a.rs"), "fn a(){}\n".repeat(70_000)).unwrap();
    let e = Env {
        cache: tmp.path().join("cache"),
        repo,
        _tmp: tmp,
    };
    index(&e, true);
    let v = q(&e, "unused", &[]);
    assert_eq!(v["unused_symbols"], 65_536);
    assert_eq!(v["capped"], true);
    assert_eq!(v["symbols_not_stored"], 70_000 - 65_536);
    // A repository under the limit carries no such field.
    let small = env();
    index(&small, true);
    let v = q(&small, "unused", &[]);
    assert!(v.get("capped").is_none() && v.get("symbols_not_stored").is_none());
}
