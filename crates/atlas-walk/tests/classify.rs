use std::fs;
use std::path::Path;

use atlas_walk::classify::{KindOverrides, classify, is_test_path};
use atlas_walk::scan::scan_bytes;
use atlas_walk::{FileKind, Lang, NodeFlags, RepoConfig, WalkOptions, walk};

fn kind_of(path: &str, body: &[u8], cfg: &RepoConfig) -> (FileKind, NodeFlags) {
    let (ov, _) = KindOverrides::new(cfg);
    let p = Path::new(path);
    classify(p, Lang::from_path(p), Some(&scan_bytes(body)), &ov)
}

fn k(path: &str) -> FileKind {
    kind_of(path, b"text\n", &RepoConfig::default()).0
}

#[test]
fn test_path_patterns_and_near_misses() {
    for yes in [
        "test/a.rs",
        "src/tests/a.rs",
        "web/__tests__/a.js",
        "spec/a.rb",
        "a/b/spec/c.rb",
        "foo_test.go",
        "x/foo_test.rs",
        "a.test.ts",
        "a.spec.tsx",
        "test_a.py",
        "pkg/test_util.py",
    ] {
        assert!(is_test_path(Path::new(yes)), "{yes}");
        assert_eq!(k(yes), FileKind::Test, "{yes}");
    }
    for no in [
        "latest/a.rs",
        "src/inspect.rs",
        "contest.py",
        "tests.rs",
        "test.rs",
        "spec.md",
        "a_test",
        "a_testing.rs",
        "atest.ts",
        "test_a.rs",
        "my.tests.ts",
        "specs/a.rb",
        "src/contest/a.rs",
        "src/testdata/a.rs",
    ] {
        assert!(!is_test_path(Path::new(no)), "{no}");
    }
}

#[test]
fn rule_order() {
    // A test path beats an extension rule.
    assert_eq!(k("tests/fixture.json"), FileKind::Test);
    assert_eq!(k("tests/logo.png"), FileKind::Test);
    // An override beats a test path.
    let cfg = RepoConfig {
        kinds: vec![
            atlas_core::KindOverride {
                path: "tests/fixture.json".into(),
                kind: FileKind::Data,
            },
            atlas_core::KindOverride {
                path: "tests/*".into(),
                kind: FileKind::Config,
            },
            atlas_core::KindOverride {
                path: "gen/**".into(),
                kind: FileKind::Generated,
            },
        ],
        ..RepoConfig::default()
    };
    assert_eq!(kind_of("tests/fixture.json", b"{}", &cfg).0, FileKind::Data);
    // First match in file order wins.
    assert_eq!(kind_of("tests/other.json", b"{}", &cfg).0, FileKind::Config);
    let (g, f) = kind_of("gen/a.rs", b"x", &cfg);
    assert_eq!(g, FileKind::Generated);
    assert!(f.contains(NodeFlags::GENERATED));
    // No match: unchanged.
    assert_eq!(kind_of("src/a.rs", b"x", &cfg).0, FileKind::Source);
}

#[test]
fn extension_tables() {
    for (p, want) in [
        ("README.MD", FileKind::Doc),
        ("docs/guide.rst", FileKind::Doc),
        ("README", FileKind::Doc),
        ("LICENSE", FileKind::Doc),
        ("CHANGELOG", FileKind::Doc),
        ("Cargo.toml", FileKind::Config),
        ("Cargo.lock", FileKind::Generated), // story #67: lock files are generated
        ("a/b.YAML", FileKind::Config),
        (".gitignore", FileKind::Config),
        (".editorconfig", FileKind::Config),
        ("Dockerfile", FileKind::Config),
        ("Makefile", FileKind::Config),
        ("CMakeLists.txt", FileKind::Config),
        ("main.tf", FileKind::Config),
        ("schema.sql", FileKind::Data),
        ("api.proto", FileKind::Data),
        ("db/migrations/0001.py", FileKind::Data),
        ("logo.PNG", FileKind::Asset),
        ("font.woff2", FileKind::Asset),
        ("main.wgsl", FileKind::Source),
        ("a/b.glsl", FileKind::Source),
        ("b.HLSL", FileKind::Source),
        ("scene.tscn", FileKind::Asset),
        ("a.zip", FileKind::Asset),
        ("src/main.rs", FileKind::Source),
        ("src/app.ts", FileKind::Source),
        ("script.sh", FileKind::Source),
    ] {
        assert_eq!(k(p), want, "{p}");
    }
}

#[test]
fn unknown_extension_text_and_binary() {
    let (kind, flags) = kind_of("x/thing.zzz", b"hello\n", &RepoConfig::default());
    assert_eq!(kind, FileKind::Source);
    assert!(flags.contains(NodeFlags::STRUCTURE_ONLY));
    let (kind, flags) = kind_of("x/thing.zzz", b"he\0llo", &RepoConfig::default());
    assert_eq!(kind, FileKind::Asset);
    assert!(!flags.contains(NodeFlags::STRUCTURE_ONLY));
    // A known language with NUL bytes (UTF-16 source) stays source.
    assert_eq!(
        kind_of("a.rs", b"f\0n\0", &RepoConfig::default()).0,
        FileKind::Source
    );
    // A known extension beats binary content (UTF-16 JSON).
    assert_eq!(
        kind_of("a.json", b"{\0}\0", &RepoConfig::default()).0,
        FileKind::Config
    );
    // A language with a grammar is not structure-only.
    assert!(
        !kind_of("a.rs", b"x", &RepoConfig::default())
            .1
            .contains(NodeFlags::STRUCTURE_ONLY)
    );
}

fn put(root: &Path, rel: &str, body: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

#[test]
fn walk_sets_kind_flags_and_scan() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "src/a.rs", b"fn a() {}\n\nfn b() {}");
    put(d.path(), "tests/t.rs", b"x\n");
    put(d.path(), "docs/x.md", b"# hi\n");
    put(d.path(), "img/p.bin", b"\0\0\0");
    put(
        d.path(),
        ".atlas/atlas.toml",
        b"[[kind]]\npath = \"docs/**\"\nkind = \"config\"\n",
    );
    let by = |threads| {
        let mut o = WalkOptions::new(d.path());
        o.threads = threads;
        walk(&o)
    };
    let r = by(1);
    let get = |n: &str| r.files.iter().find(|f| f.rel_path == Path::new(n)).unwrap();
    assert_eq!(get("src/a.rs").kind, FileKind::Source);
    let s = get("src/a.rs").scan.as_ref().unwrap();
    assert_eq!(
        (s.total_lines, s.non_blank_lines, s.max_line_bytes),
        (3, 2, 9)
    );
    assert_eq!(get("tests/t.rs").kind, FileKind::Test);
    assert!(get("tests/t.rs").flags.contains(NodeFlags::TEST));
    assert_eq!(get("docs/x.md").kind, FileKind::Config);
    assert_eq!(get("img/p.bin").kind, FileKind::Asset);
    assert!(get("img/p.bin").scan.as_ref().unwrap().binary);
    // Identical across thread counts.
    let r4 = by(4);
    assert_eq!(r.files, r4.files);
}

#[test]
fn license_names_and_empty_patterns() {
    for p in ["LICENSE-MIT", "COPYING", "CONTRIBUTING", "README.markdown"] {
        assert_eq!(k(p), FileKind::Doc, "{p}");
    }
    let cfg = RepoConfig {
        kinds: vec![atlas_core::KindOverride {
            path: "!docs/**".into(),
            kind: FileKind::Doc,
        }],
        ..RepoConfig::default()
    };
    let (ov, probs) = KindOverrides::new(&cfg);
    assert_eq!(probs.len(), 1);
    assert!(ov.find(Path::new("docs/a.rs")).is_none());
}

#[cfg(unix)]
#[test]
fn symlink_is_not_test() {
    let d = tempfile::tempdir().unwrap();
    fs::create_dir_all(d.path().join("tests")).unwrap();
    std::os::unix::fs::symlink("../x", d.path().join("tests/link")).unwrap();
    let r = walk(&WalkOptions::new(d.path()));
    let f = &r.files[0];
    assert!(f.is_symlink);
    assert_eq!(f.kind, FileKind::Source);
    assert!(!f.flags.contains(NodeFlags::TEST));
}

#[test]
fn shaders_are_source_with_structure_only() {
    for p in ["main.wgsl", "a.glsl", "a.hlsl"] {
        let (kind, flags) = kind_of(p, b"void main() {}\n", &RepoConfig::default());
        assert_eq!(kind, FileKind::Source, "{p}");
        assert!(flags.contains(NodeFlags::STRUCTURE_ONLY), "{p}");
    }
}

#[test]
fn requirements_lists_are_config() {
    for yes in [
        "requirements.txt",
        "sub/requirements.txt",
        "Requirements.TXT",
        "requirements-dev.txt",
        "requirements_dev.txt",
        "requirements/base.txt",
        "src/requirements/readme.txt",
        // The name rule ignores the folder.
        "docs/requirements-overview.txt",
    ] {
        assert_eq!(k(yes), FileKind::Config, "{yes}");
    }
    for no in [
        "notes.txt",
        "requirements.md",
        "requirementsfoo.txt",
        "my-requirements.txt",
        "requirements/deep/a.txt",
        "requirements/base.md",
        "docs/requirements.rst",
    ] {
        assert_ne!(k(no), FileKind::Config, "{no}");
    }
    assert_eq!(k("notes.txt"), FileKind::Doc);
    let cfg: RepoConfig = {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path(),
            ".atlas/atlas.toml",
            b"[[kind]]\npath = \"requirements.txt\"\nkind = \"doc\"\n",
        );
        atlas_walk::load_config(d.path()).0
    };
    assert_eq!(kind_of("requirements.txt", b"x\n", &cfg).0, FileKind::Doc);
}
