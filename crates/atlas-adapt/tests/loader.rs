use std::fs;
use std::path::{Path, PathBuf};

use atlas_adapt::{Declaration, Origin, Rule, load};
use atlas_core::Lang;
use atlas_parse::lang::language;
use tempfile::tempdir;
use tree_sitter::{Parser, QueryCursor, StreamingIterator};

const MANIFEST: &str = include_str!("fixtures/board.toml");
const ENTRY: &str = include_str!("fixtures/queries/register.scm");
const EDGE: &str = include_str!("fixtures/queries/send.scm");

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn project(repo: &Path) -> PathBuf {
    let root = repo.join(".atlas/adapters");
    fs::create_dir_all(root.join("queries")).unwrap();
    fs::write(root.join("queries/register.scm"), ENTRY).unwrap();
    fs::write(root.join("queries/send.scm"), EDGE).unwrap();
    root
}

fn captures(rule: &Rule) -> Vec<(&str, &str)> {
    let src = include_str!("fixtures/board.ts");
    let mut parser = Parser::new();
    let grammar = language(Lang::TypeScript).unwrap();
    parser.set_language(&grammar).unwrap();
    let tree = parser.parse(src, None).unwrap();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&rule.query, tree.root_node(), src.as_bytes());
    let names = rule.query.capture_names();
    let values = matches
        .next()
        .unwrap()
        .captures()
        .iter()
        .map(|c| (names[c.index as usize], &src[c.node.byte_range()]))
        .collect();
    assert!(matches.next().is_none());
    values
}

#[test]
fn loads_both_declarations_and_captures_only_the_expected_calls() {
    let result = load(Some(&fixtures()), None);
    assert_eq!(result.diagnostics, []);
    let [adapter] = &result.adapters[..] else {
        panic!("expected one adapter");
    };
    assert!(adapter.detects(Lang::TypeScript, "board"));
    assert!(!adapter.detects(Lang::JavaScript, "board"));
    assert!(!adapter.detects(Lang::TypeScript, "cardboard"));
    let [entry, edge] = &adapter.rules[..] else {
        panic!("expected two rules");
    };
    assert_eq!(entry.declaration, Declaration::HttpRoute);
    assert_eq!(edge.declaration, Declaration::SendsToHttpRoute);
    assert_eq!(
        captures(entry),
        [
            ("name", "register"),
            ("method", "GET"),
            ("path", "\"/cards\""),
            ("handler", "listCards"),
        ]
    );
    assert_eq!(
        captures(edge),
        [
            ("target", "send"),
            ("method", "GET"),
            ("path", "\"/cards\""),
            ("resource", "board"),
        ]
    );
}

#[test]
fn deterministic_catalogue_keeps_valid_siblings_and_reports_all_conflicts() {
    let repo = tempdir().unwrap();
    let root = repo.path();
    assert!(load(None, Some(root)).diagnostics.is_empty());
    let dir = project(root);
    for (file, name) in [
        ("z", "alpha"),
        ("a", "omega"),
        ("b", "board"),
        ("c", "board"),
    ] {
        let text = MANIFEST.replace("name = \"board\"", &format!("name = \"{name}\""));
        fs::write(dir.join(format!("{file}.toml")), text).unwrap();
    }
    fs::write(dir.join("broken.toml"), "[adapter").unwrap();
    let scan = || load(Some(&fixtures()), Some(root));
    let result = scan();
    assert_eq!(result.diagnostics, scan().diagnostics);
    assert_eq!(result.diagnostics.len(), 4);
    assert_eq!(result.diagnostics[0].file, "broken.toml");
    for issue in &result.diagnostics[1..] {
        assert!(issue.message.contains("duplicate"));
    }
    let names: Vec<_> = result.adapters.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["alpha", "omega"]);
    assert_eq!(result.adapters[0].origin, Origin::Project);
    assert_eq!(captures(&result.adapters[0].rules[0])[3].1, "listCards");
}

fn rejected(dir: &Path, manifest: &str, expected: &str) {
    fs::write(dir.join("bad.toml"), manifest).unwrap();
    let result = load(Some(dir), None);
    assert!(result.adapters.is_empty());
    let [issue] = &result.diagnostics[..] else {
        panic!("expected one diagnostic, got {:?}", result.diagnostics);
    };
    assert_eq!(issue.file, "bad.toml");
    assert!(issue.message.contains(expected), "{issue:?}");
    assert!(!issue.message.contains("PRIVATE"));
    assert!(!issue.message.contains(dir.to_string_lossy().as_ref()));
    assert!(!issue.message.chars().any(char::is_control));
}

#[test]
fn rejects_unsupported_manifests_and_uses_the_declared_grammar() {
    let repo = tempdir().unwrap();
    let dir = project(repo.path());
    for (from, to, expected) in [
        ("board", "", "adapter.name"),
        ("typescript", "other", "grammar"),
        ("typescript", "rust", "invalid query"),
        ("typescript", "PRIVATE", "language"),
        ("import", "script", "unsupported"),
        ("sends", "runs", "edge[0]"),
        ("http_route", "PRIVATE", "entry_point[0]"),
    ] {
        rejected(&dir, &MANIFEST.replace(from, to), expected);
    }
    rejected(&dir, "[adapter\nPRIVATE", "byte");
    let missing = MANIFEST.replace("match = \"http_route\"", "");
    rejected(&dir, &missing, "missing field `match`");
}

#[test]
fn rejects_escapes_and_never_runs_scripts() {
    let repo = tempdir().unwrap();
    let dir = project(repo.path());
    let marker = repo.path().join("RAN");
    let path = marker.to_string_lossy().replace('\\', "/");
    fs::write(dir.join("run.sh"), format!("touch \"{path}\"")).unwrap();
    let package = r#"{"scripts":{"postinstall":"echo ran > \"MARKER\""}}"#;
    let package = package.replace("MARKER", &path);
    fs::write(repo.path().join("package.json"), package).unwrap();
    for path in [
        "/PRIVATE/read.scm",
        "C:/PRIVATE/read.scm",
        "C:PRIVATE.scm",
        r"\\PRIVATE\share\read.scm",
        r"..\PRIVATE.scm",
        "../PRIVATE.scm",
        "queries/../../PRIVATE.scm",
    ] {
        let literal = format!("'{path}'");
        let text = MANIFEST.replace("\"queries/register.scm\"", &literal);
        rejected(&dir, &text, "relative query path");
    }
    let script = MANIFEST.replace("queries/register.scm", "run.sh");
    rejected(&dir, &script, ".scm");
    fs::write(dir.join("valid.toml"), MANIFEST).unwrap();
    let result = load(None, Some(repo.path()));
    assert_eq!(result.adapters.len(), 1);
    assert_eq!(result.diagnostics.len(), 1);
    assert_eq!(result.diagnostics[0].origin, Origin::Project);
    assert!(!marker.exists());
}

#[cfg(target_os = "linux")]
#[test]
fn hostile_filenames_are_escaped_without_hiding_other_adapters() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let repo = tempdir().unwrap();
    let dir = project(repo.path());
    let invalid = OsStr::from_bytes(b"bad\xff.toml");
    fs::write(dir.join(invalid), MANIFEST).unwrap();
    fs::write(dir.join("line\nbreak.toml"), "[").unwrap();
    fs::write(dir.join("valid.toml"), MANIFEST).unwrap();
    let result = load(None, Some(repo.path()));
    assert_eq!(result.adapters.len(), 1);
    assert_eq!(result.diagnostics.len(), 2);
    assert_eq!(result.diagnostics[0].file, r"bad\xff.toml");
    assert_eq!(result.diagnostics[1].file, r"line\nbreak.toml");
}

#[test]
fn validates_each_pattern_and_reports_the_query_file() {
    let repo = tempdir().unwrap();
    let dir = project(repo.path());
    for (source, expected) in [
        ("(PRIVATE".to_owned(), "register.scm:1:"),
        ("; nothing".to_owned(), "query pattern"),
        (ENTRY.replace("@handler", "@other"), "@other"),
        (ENTRY.replace("@handler", "@name"), "@handler"),
        (format!("{ENTRY}\n(identifier) @target"), "pattern 1"),
        (ENTRY.replace("#eq?", "#run!"), "unsupported predicate"),
    ] {
        fs::write(dir.join("queries/register.scm"), source).unwrap();
        rejected(&dir, MANIFEST, expected);
    }
    fs::write(dir.join("queries/register.scm"), ENTRY).unwrap();
    fs::write(dir.join("queries/send.scm"), "(identifier) @method").unwrap();
    rejected(&dir, MANIFEST, "requires @path");
}

#[cfg(unix)]
#[test]
fn refuses_links_in_manifest_query_and_project_directory() {
    use std::os::unix::fs::symlink;

    let repo = tempdir().unwrap();
    let root = repo.path();
    let dir = project(root);
    symlink(fixtures().join("board.toml"), dir.join("link.toml")).unwrap();
    symlink(fixtures(), dir.join("outside")).unwrap();
    let text = MANIFEST.replace("queries/", "outside/queries/");
    fs::write(dir.join("escape.toml"), text).unwrap();
    let result = load(None, Some(root));
    assert!(result.adapters.is_empty());
    assert_eq!(result.diagnostics.len(), 2);
    for issue in result.diagnostics {
        assert!(issue.message.contains("links"));
    }

    let other = tempdir().unwrap();
    symlink(root.join(".atlas"), other.path().join(".atlas")).unwrap();
    let result = load(None, Some(other.path()));
    assert!(result.adapters.is_empty());
    assert_eq!(result.diagnostics.len(), 1);
    assert!(result.diagnostics[0].message.contains("links"));
}
