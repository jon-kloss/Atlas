use std::fs;
use std::path::Path;

use atlas_walk::{Lang, WalkOptions, WalkResult, walk};

fn put(root: &Path, rel: &str, body: &[u8]) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn names(r: &WalkResult) -> Vec<String> {
    r.files
        .iter()
        .map(|f| f.rel_path.to_string_lossy().replace('\\', "/"))
        .collect()
}

fn fixture(root: &Path) {
    put(root, ".gitignore", b"*.log\nbuild/\n");
    put(root, ".hidden", b"x");
    put(root, "a.rs", b"fn main() {}");
    put(root, "empty.txt", b"");
    put(root, "debug.log", b"ignored");
    put(root, "build/out.c", b"ignored");
    put(root, "src/lib.py", b"print(1)");
    put(root, "src/.gitignore", b"secret.ts\n");
    put(root, "src/secret.ts", b"ignored");
    put(root, "src/keep.ts", b"keep");
    put(root, "node_modules/x/index.js", b"ignored");
    put(root, "sub/vendor/v.c", b"ignored");
    put(root, "sub/third_party/t.c", b"ignored");
    put(root, ".git/config", b"ignored");
    put(root, ".git/HEAD", b"ignored");
}

const EXPECTED: &[&str] = &[
    ".gitignore",
    ".hidden",
    "a.rs",
    "empty.txt",
    "src/.gitignore",
    "src/keep.ts",
    "src/lib.py",
];

#[test]
fn fixture_with_and_without_git_folder() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    let with_git = walk(&WalkOptions::new(d.path()));
    assert_eq!(names(&with_git), EXPECTED);
    assert_eq!(with_git.stats.errors, 0);
    fs::remove_dir_all(d.path().join(".git")).unwrap();
    let without = walk(&WalkOptions::new(d.path()));
    assert_eq!(names(&without), EXPECTED);
}

#[test]
fn parent_gitignore_is_ignored() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), ".gitignore", b"*\n");
    let root = d.path().join("repo");
    put(&root, "a.rs", b"x");
    put(&root, "b.py", b"x");
    assert_eq!(names(&walk(&WalkOptions::new(&root))), ["a.rs", "b.py"]);
}

#[test]
fn order_is_stable_across_runs_and_threads() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    for i in 0..200 {
        put(d.path(), &format!("many/d{}/f{}.rs", i % 13, i), b"z");
    }
    let base = walk(&WalkOptions {
        threads: 1,
        ..WalkOptions::new(d.path())
    });
    for t in [1, 2, 4, 8, 0] {
        for _ in 0..3 {
            let r = walk(&WalkOptions {
                threads: t,
                ..WalkOptions::new(d.path())
            });
            assert_eq!(r.files, base.files, "threads={t}");
        }
    }
    // Sorted by path bytes (separator included, so on Windows `\\` not `/`).
    assert!(
        base.files
            .windows(2)
            .all(|w| atlas_walk::cmp_path_bytes(&w[0].rel_path, &w[1].rel_path).is_lt())
    );
}

#[test]
fn hashes_match_reference_blake3() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    let r = walk(&WalkOptions::new(d.path()));
    for f in &r.files {
        let bytes = fs::read(d.path().join(&f.rel_path)).unwrap();
        assert_eq!(
            f.hash,
            Some(*blake3::hash(&bytes).as_bytes()),
            "{:?}",
            f.rel_path
        );
        assert_eq!(f.size, bytes.len() as u64);
    }
    let empty = r
        .files
        .iter()
        .find(|f| f.rel_path == Path::new("empty.txt"))
        .unwrap();
    assert_eq!(empty.hash, Some(*blake3::hash(b"").as_bytes()));
    let off = walk(&WalkOptions {
        hash: false,
        ..WalkOptions::new(d.path())
    });
    assert!(off.files.iter().all(|f| f.hash.is_none()));
    assert_eq!(off.files.len(), r.files.len());
}

#[test]
fn large_files_are_listed_but_not_parsed() {
    let d = tempfile::tempdir().unwrap();
    let max = 2 * 1024 * 1024;
    put(d.path(), "big.c", &vec![b'a'; max + 1]);
    put(d.path(), "edge.c", &vec![b'a'; max]);
    let r = walk(&WalkOptions::new(d.path()));
    let get = |n: &str| r.files.iter().find(|f| f.rel_path == Path::new(n)).unwrap();
    assert!(!get("big.c").parse);
    assert!(get("edge.c").parse);
    assert_eq!(r.stats.skipped_large, 1);
}

#[test]
fn languages_by_extension() {
    let cases = [
        ("a.c", Lang::C),
        ("a.h", Lang::C),
        ("a.cpp", Lang::Cpp),
        ("a.hpp", Lang::Cpp),
        ("a.rs", Lang::Rust),
        ("a.py", Lang::Python),
        ("a.ts", Lang::TypeScript),
        ("a.tsx", Lang::Tsx),
        ("a.js", Lang::JavaScript),
        ("a.jsx", Lang::JavaScript),
        ("Makefile", Lang::Other),
        ("a.RS", Lang::Other),
    ];
    for (n, l) in cases {
        assert_eq!(Lang::from_path(Path::new(n)), l, "{n}");
    }
}

#[test]
fn single_file_empty_and_missing_roots() {
    let d = tempfile::tempdir().unwrap();
    let e = walk(&WalkOptions::new(d.path()));
    assert!(e.files.is_empty() && e.errors.is_empty());
    put(d.path(), "one.rs", b"x");
    let r = walk(&WalkOptions::new(d.path().join("one.rs")));
    assert_eq!(names(&r), ["one.rs"]);
    let m = walk(&WalkOptions::new(d.path().join("nope")));
    assert!(m.files.is_empty());
    assert_eq!(m.stats.errors, 1);
}

#[cfg(unix)]
#[test]
fn non_utf8_name_does_not_panic() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let d = tempfile::tempdir().unwrap();
    let name = OsStr::from_bytes(b"bad\xff\xfe.rs");
    if fs::write(d.path().join(name), b"x").is_err() {
        // Some file systems (APFS on macOS) refuse non-UTF-8 names.
        eprintln!("skipped: file system rejects non-UTF-8 names");
        return;
    }
    put(d.path(), "ok.rs", b"y");
    let r = walk(&WalkOptions::new(d.path()));
    assert_eq!(r.files.len(), 2);
    assert!(
        r.files
            .iter()
            .any(|f| f.rel_path.as_os_str() == name && f.hash.is_some())
    );
}

#[cfg(unix)]
#[test]
fn unreadable_file_is_an_error_not_a_panic() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "ok.rs", b"y");
    put(d.path(), "locked.rs", b"z");
    let p = d.path().join("locked.rs");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&p).is_ok() {
        // Running as root: permissions do not apply, nothing to test.
        eprintln!("skipped: file is readable despite mode 000");
        return;
    }
    let r = walk(&WalkOptions::new(d.path()));
    assert_eq!(r.stats.errors, 1);
    let f = r
        .files
        .iter()
        .find(|f| f.rel_path == Path::new("locked.rs"))
        .unwrap();
    assert!(f.hash.is_none());
    assert!(
        r.files
            .iter()
            .any(|f| f.rel_path == Path::new("ok.rs") && f.hash.is_some())
    );
}

#[cfg(unix)]
#[test]
fn symlinks_outside_the_root_are_listed_not_followed() {
    let d = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "secret.rs", b"s");
    put(d.path(), "real/a.rs", b"a");
    std::os::unix::fs::symlink(outside.path(), d.path().join("out")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret.rs"), d.path().join("lnk.rs")).unwrap();
    std::os::unix::fs::symlink(d.path().join("nowhere"), d.path().join("dangling")).unwrap();
    let r = walk(&WalkOptions::new(d.path()));
    assert_eq!(names(&r), ["dangling", "lnk.rs", "out", "real/a.rs"]);
    assert_eq!(r.stats.symlinks, 3);
    assert!(
        r.files
            .iter()
            .filter(|f| f.is_symlink)
            .all(|f| f.size == 0 && !f.parse && f.hash.is_none() && f.link_target.is_none())
    );
}

#[test]
fn stats_are_exact_and_thread_independent() {
    let d = tempfile::tempdir().unwrap();
    fixture(d.path());
    for threads in [1, 8] {
        let s = walk(&WalkOptions {
            threads,
            ..WalkOptions::new(d.path())
        })
        .stats;
        assert_eq!(s.files, EXPECTED.len() as u64);
        // .git, node_modules, sub/vendor, sub/third_party
        assert_eq!(s.skipped_ignored, 4, "threads={threads}");
        // src, sub (entered, its children pruned)
        assert_eq!(s.dirs, 2, "threads={threads}");
        assert_eq!(s.bytes, 13 + 1 + 12 + 10 + 4 + 8, "threads={threads}");
        assert_eq!((s.errors, s.skipped_large, s.symlinks), (0, 0, 0));
    }
}
