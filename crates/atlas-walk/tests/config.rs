use std::fs;
use std::path::Path;

use atlas_core::FileKind;
use atlas_walk::config::{MAX_CONFIG_BYTES, parse_config};
use atlas_walk::{Severity, WalkOptions, load_config, walk};

fn put(root: &Path, rel: &str, body: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn names(root: &Path) -> Vec<String> {
    walk(&WalkOptions::new(root))
        .files
        .iter()
        .map(|f| f.rel_path.to_string_lossy().replace('\\', "/"))
        .collect()
}

fn tree(root: &Path) {
    put(root, "src/a.rs", b"fn a(){}");
    put(root, "src/gen/b.rs", b"fn b(){}");
    put(root, "docs/deep/x.md", b"x");
    put(root, "keep.txt", b"k");
    put(root, "a/b/c/out.log", b"l");
    put(
        root,
        ".atlas/atlas.toml",
        b"[index]\nignore = [\"gen/\", \"*.log\", \"/docs\"]\n",
    );
}

#[test]
fn adapter_settings_do_not_hide_walk_settings_or_raise_unknown_section_notes() {
    let text = "[adapters]\ndisabled = ['board']\n[index]\nignore = ['skip']";
    let (config, problems) = parse_config(text);
    assert!(problems.is_empty());
    assert_eq!(config.index.ignore, ["skip"]);
}

#[test]
fn ignore_patterns_remove_files_and_folders_at_any_depth() {
    for with_git in [false, true] {
        let d = tempfile::tempdir().unwrap();
        tree(d.path());
        if with_git {
            fs::create_dir(d.path().join(".git")).unwrap();
        }
        assert_eq!(names(d.path()), ["keep.txt", "src/a.rs"]);
    }
}

#[test]
fn atlas_folder_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), ".atlas/atlas.toml", b"");
    put(d.path(), ".atlas/layout.lock", b"x");
    put(d.path(), "a.rs", b"");
    assert_eq!(names(d.path()), ["a.rs"]);
}

#[test]
fn walk_is_deterministic_with_rules() {
    let d = tempfile::tempdir().unwrap();
    tree(d.path());
    let one = walk(&WalkOptions {
        threads: 1,
        ..WalkOptions::new(d.path())
    });
    let many = walk(&WalkOptions {
        threads: 8,
        ..WalkOptions::new(d.path())
    });
    assert_eq!(one.files, many.files);
    assert_eq!(one.stats.skipped_ignored, many.stats.skipped_ignored);
}

#[test]
fn max_parse_bytes_comes_from_the_file() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        ".atlas/atlas.toml",
        b"[index]\nmax_parse_bytes = 10\n",
    );
    put(d.path(), "big.rs", &[b'a'; 11]);
    put(d.path(), "small.rs", &[b'a'; 10]);
    let r = walk(&WalkOptions::new(d.path()));
    let big = r
        .files
        .iter()
        .find(|f| f.rel_path.ends_with("big.rs"))
        .unwrap();
    let small = r
        .files
        .iter()
        .find(|f| f.rel_path.ends_with("small.rs"))
        .unwrap();
    assert!(!big.parse && small.parse);
    assert_eq!(r.config.index.max_parse_bytes, Some(10));
}

#[test]
fn explicit_config_is_used_without_reading_the_file() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        ".atlas/atlas.toml",
        b"[index]\nignore = [\"a.rs\"]\n",
    );
    put(d.path(), "a.rs", b"");
    put(d.path(), "b.rs", b"");
    let r = walk(&WalkOptions {
        config: Some(Default::default()),
        ..WalkOptions::new(d.path())
    });
    assert_eq!(r.files.len(), 2);
}

#[test]
fn hostile_files_never_panic_and_the_walk_runs_with_defaults() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", vec![]),
        ("binary", (0..=255u8).cycle().take(4096).collect()),
        ("broken", b"[index\nignore = ".to_vec()),
        ("oversized", vec![b'#'; MAX_CONFIG_BYTES as usize + 1]),
        (
            "utf16",
            "[index]\n"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        ),
        ("types", b"id = 3\nindex = \"x\"\nkind = 1\n".to_vec()),
        (
            "deep",
            format!("a = {}1{}", "[".repeat(5000), "]".repeat(5000)).into_bytes(),
        ),
    ];
    for (name, body) in cases {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), ".atlas/atlas.toml", &body);
        put(d.path(), "a.rs", b"");
        let r = walk(&WalkOptions::new(d.path()));
        assert_eq!(r.files.len(), 1, "{name}");
        if name != "empty" {
            assert!(
                r.config_problems
                    .iter()
                    .any(|p| p.severity == Severity::Problem),
                "{name}: {:?}",
                r.config_problems
            );
        }
    }
}

#[test]
fn syntax_error_names_the_line() {
    let (c, p) = parse_config("id = \"x\"\n\n[index]\nignore = [\n");
    assert_eq!(c, Default::default());
    assert_eq!(p.len(), 1);
    assert!(p[0].line.is_some_and(|l| l >= 3), "{p:?}");
}

#[test]
fn wrong_type_costs_only_that_part() {
    let text = "id = \"repo\"\n[index]\nignore = [\"x\", 4]\nmax_parse_bytes = \"big\"\non_demand_files = 5\n";
    let (c, p) = parse_config(text);
    assert_eq!(c.id.as_deref(), Some("repo"));
    assert_eq!(c.index.ignore, ["x"]);
    assert_eq!(c.index.max_parse_bytes, None);
    assert_eq!(c.index.on_demand_files, Some(5));
    let lines: Vec<_> = p.iter().map(|p| p.line).collect();
    assert_eq!(lines, [Some(3), Some(4)], "{p:?}");
}

#[test]
fn unknown_keys_are_notes_only() {
    let text = "future = 1\n[index]\nnew_key = true\n[districts]\nx = 1\n[[kind]]\npath = \"t/**\"\nkind = \"test\"\nextra = 1\n";
    let (c, p) = parse_config(text);
    assert!(p.iter().all(|p| p.severity == Severity::Note), "{p:?}");
    assert_eq!(p.len(), 4);
    assert_eq!(c.kinds.len(), 1);
    assert_eq!(c.kinds[0].kind, FileKind::Test);
}

#[test]
fn bad_kind_entries_are_skipped() {
    let text = "[[kind]]\npath = \"a\"\nkind = \"nonsense\"\n[[kind]]\nkind = \"doc\"\n[[kind]]\npath = \"ok\"\nkind = \"generated\"\n";
    let (c, p) = parse_config(text);
    assert_eq!(c.kinds.len(), 1);
    assert_eq!(c.kinds[0].path, "ok");
    assert_eq!(
        p.iter().filter(|p| p.severity == Severity::Problem).count(),
        2
    );
}

#[test]
fn negative_numbers_are_a_problem() {
    let (c, p) = parse_config("[index]\nmax_parse_bytes = -1\n");
    assert_eq!(c.index.max_parse_bytes, None);
    assert_eq!(p.len(), 1);
}

#[test]
fn invalid_pattern_is_reported_and_others_apply() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        ".atlas/atlas.toml",
        b"[index]\nignore = [\"[z-a]\", \"b.rs\"]\n",
    );
    put(d.path(), "a.rs", b"");
    put(d.path(), "b.rs", b"");
    let r = walk(&WalkOptions::new(d.path()));
    assert_eq!(r.files.len(), 1);
    assert!(
        r.config_problems
            .iter()
            .any(|p| p.message.contains("`[z-a]`"))
    );
}

#[test]
fn missing_file_is_default_without_problems() {
    let d = tempfile::tempdir().unwrap();
    let (c, p) = load_config(d.path());
    assert_eq!(c, Default::default());
    assert!(p.is_empty());
}

#[cfg(unix)]
#[test]
fn symlinked_config_is_not_followed() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "x.toml", b"[index]\nignore = [\"a.rs\"]\n");
    fs::create_dir(d.path().join(".atlas")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("x.toml"),
        d.path().join(".atlas/atlas.toml"),
    )
    .unwrap();
    put(d.path(), "a.rs", b"");
    let r = walk(&WalkOptions::new(d.path()));
    assert_eq!(r.files.len(), 1);
    assert!(!r.config_problems.is_empty());
}

#[test]
fn anchored_pattern_with_relative_root_named_like_a_subfolder() {
    let d = tempfile::tempdir().unwrap();
    put(
        d.path(),
        "proj/.atlas/atlas.toml",
        b"[index]\nignore = [\"/proj/gen/\"]\n",
    );
    put(d.path(), "proj/gen/a.rs", b"");
    put(d.path(), "proj/proj/gen/b.rs", b"");
    let cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(d.path()).unwrap();
    let r = walk(&WalkOptions::new("proj"));
    std::env::set_current_dir(cwd).unwrap();
    let n: Vec<_> = r
        .files
        .iter()
        .map(|f| f.rel_path.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(n, ["gen/a.rs"]); // `/proj/gen/` is anchored at the root: only the nested one goes
}

#[test]
fn single_file_root_has_no_config_problem() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "one.rs", b"");
    put(d.path(), ".atlas", b"not a directory");
    let r = walk(&WalkOptions::new(d.path().join("one.rs")));
    assert!(r.config_problems.is_empty(), "{:?}", r.config_problems);
    assert!(!load_config(d.path()).1.is_empty());
}

#[test]
fn only_the_root_atlas_folder_is_pruned() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), ".atlas/x", b"");
    put(d.path(), "pkg/.atlas/y", b"");
    assert_eq!(names(d.path()), ["pkg/.atlas/y"]);
}

#[test]
fn teams_table_is_read_and_bad_entries_cost_only_themselves() {
    let (cfg, probs) = parse_config(
        "[teams]\nplatform = [\"@person-a\", \"author.b@example.invalid\"]\nbad = \"x\"\nmixed = [\"@c\", 3]\n",
    );
    assert_eq!(
        cfg.teams["platform"],
        ["@person-a", "author.b@example.invalid"]
    );
    assert!(!cfg.teams.contains_key("bad"));
    assert_eq!(cfg.teams["mixed"], ["@c"]);
    assert_eq!(
        probs
            .iter()
            .filter(|p| p.severity == Severity::Problem)
            .count(),
        2
    );
    assert!(
        parse_config("teams = 1\n")
            .1
            .iter()
            .any(|p| p.severity == Severity::Problem)
    );
}
