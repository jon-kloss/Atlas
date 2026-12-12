//! Symlinks, Git LFS pointers, submodules and awkward names (SDD 21).
//! Tests that create symlinks are Unix-only: creating them on Windows needs
//! privileges the CI runner may not have, so link behaviour there is not covered.

use std::fs;
use std::path::Path;

use atlas_walk::{
    FileKind, ManifestKind, NodeFlags, WalkOptions, WalkResult, discover_units_with,
    units::disk_reader, walk,
};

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

fn find<'a>(r: &'a WalkResult, rel: &str) -> &'a atlas_walk::FileEntry {
    r.files
        .iter()
        .find(|f| f.rel_path == Path::new(rel))
        .unwrap_or_else(|| panic!("{rel} missing from {:?}", names(r)))
}

const POINTER: &[u8] =
    b"version https://git-lfs.github.com/spec/v1\noid sha256:4d7a2146\nsize 84000\n";

#[test]
fn lfs_pointer_is_an_asset_with_logical_size() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "big.bin", POINTER);
    let mut long = b"version https://git-lfs.github.com/spec/v1\nsize 7\n".to_vec();
    long.resize(2048, b'x');
    put(d.path(), "notes.txt", &long);
    let r = walk(&WalkOptions::new(d.path()));
    let p = find(&r, "big.bin");
    assert_eq!(p.kind, FileKind::Asset);
    assert!(p.flags.contains(NodeFlags::LFS_POINTER));
    assert_eq!(p.logical_size, 84000);
    assert_eq!(p.size, POINTER.len() as u64);
    assert!(!p.parse);
    let n = find(&r, "notes.txt");
    assert!(!n.flags.contains(NodeFlags::LFS_POINTER));
    assert_eq!(n.logical_size, n.size);
}

#[test]
fn submodule_roots_become_units() {
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "a.rs", b"a");
    put(
        d.path(),
        "mods/lib/.git",
        b"gitdir: ../../.git/modules/lib\n",
    );
    put(d.path(), "mods/lib/x.c", b"x");
    put(
        d.path(),
        "nested/inner/.git/HEAD",
        b"ref: refs/heads/main\n",
    );
    put(d.path(), "nested/inner/y.c", b"y");
    put(d.path(), "pkg/.git", b"gitdir: x\n");
    put(d.path(), "pkg/package.json", br#"{"name":"pkg"}"#);
    let r = walk(&WalkOptions::new(d.path()));
    let roots: Vec<_> = r
        .submodule_roots
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    assert_eq!(roots, ["mods/lib", "nested/inner", "pkg"]);
    assert!(names(&r).contains(&"mods/lib/x.c".to_string()));
    let units = discover_units_with(&r.files, &r.submodule_roots, "repo", &disk_reader(d.path()));
    let kinds: Vec<_> = units
        .iter()
        .map(|u| (u.root.display().to_string(), u.manifest))
        .collect();
    assert_eq!(
        kinds,
        [
            ("mods/lib".to_string(), ManifestKind::Submodule),
            ("nested/inner".to_string(), ManifestKind::Submodule),
            ("pkg".to_string(), ManifestKind::PackageJson),
        ]
    );
}

#[test]
fn empty_folder_gives_no_files_and_no_error() {
    let d = tempfile::tempdir().unwrap();
    let r = walk(&WalkOptions::new(d.path()));
    assert!(r.files.is_empty() && r.errors.is_empty() && r.submodule_roots.is_empty());
    assert_eq!(r.stats.files, 0);
}

#[cfg(target_os = "linux")]
#[test]
fn case_twins_and_non_utf8_names() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let d = tempfile::tempdir().unwrap();
    put(d.path(), "A.txt", b"upper");
    put(d.path(), "a.txt", b"lower");
    let odd = OsString::from_vec(b"caf\xe9.rs".to_vec());
    fs::write(d.path().join(&odd), b"fn f() {}").unwrap();
    let r = walk(&WalkOptions::new(d.path()));
    assert_eq!(r.files.len(), 3);
    assert!(r.errors.is_empty());
    assert_eq!(r.files[0].rel_path, Path::new("A.txt"));
    assert_eq!(r.files[1].rel_path, Path::new("a.txt"));
    assert_eq!(r.files[2].rel_path.as_os_str(), odd.as_os_str());
    assert_eq!(r.files[2].lang, atlas_walk::Lang::Rust);
    assert_ne!(r.files[0].hash, r.files[1].hash);
}

#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    #[test]
    fn file_link_inside_has_target_content() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "real/a.rs", b"fn a() {}\n");
        symlink(d.path().join("real/a.rs"), d.path().join("lnk.rs")).unwrap();
        let r = walk(&WalkOptions::new(d.path()));
        let l = find(&r, "lnk.rs");
        let t = find(&r, "real/a.rs");
        assert!(l.is_symlink && l.flags.contains(NodeFlags::SYMLINK));
        assert_eq!(
            (l.size, l.hash, l.lang, l.parse),
            (t.size, t.hash, t.lang, true)
        );
        assert_eq!(
            l.link_target.as_ref().unwrap().display().to_string(),
            "real/a.rs"
        );
        assert_eq!(r.stats.symlinks, 1);
        assert_eq!(r.stats.bytes, 2 * t.size);
    }

    #[test]
    fn links_leaving_the_root_are_never_opened() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        put(outside.path(), "secret.rs", b"SENTINEL");
        put(outside.path(), "dir/s.rs", b"SENTINEL");
        symlink(outside.path().join("secret.rs"), d.path().join("f.rs")).unwrap();
        symlink(outside.path().join("dir"), d.path().join("d")).unwrap();
        symlink("/etc", d.path().join("etc")).unwrap();
        symlink("missing", d.path().join("gone")).unwrap();
        let r = walk(&WalkOptions::new(d.path()));
        assert_eq!(names(&r), ["d", "etc", "f.rs", "gone"]);
        assert!(r.errors.is_empty());
        for f in &r.files {
            assert!(f.is_symlink && f.hash.is_none() && f.size == 0 && !f.parse);
            assert!(f.link_target.is_none() && f.flags.contains(NodeFlags::SYMLINK));
        }
    }

    #[test]
    fn folder_link_is_followed_once() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "real/a.rs", b"a");
        put(d.path(), "real/sub/b.rs", b"b");
        symlink(d.path().join("real"), d.path().join("alias")).unwrap();
        let r = walk(&WalkOptions::new(d.path()));
        assert_eq!(
            names(&r),
            ["alias/a.rs", "alias/sub/b.rs", "real/a.rs", "real/sub/b.rs"]
        );
        assert_eq!(find(&r, "alias/a.rs").hash, find(&r, "real/a.rs").hash);
        assert!(!find(&r, "alias/a.rs").is_symlink);
        // Files reached through the link say so and name the real file; the
        // originals carry neither.
        let via = find(&r, "alias/sub/b.rs");
        assert!(via.flags.contains(NodeFlags::VIA_LINK));
        assert!(!via.flags.contains(NodeFlags::SYMLINK));
        assert_eq!(
            via.link_target.as_ref().unwrap().display().to_string(),
            "real/sub/b.rs"
        );
        let orig = find(&r, "real/sub/b.rs");
        assert!(!orig.flags.contains(NodeFlags::VIA_LINK) && orig.link_target.is_none());
        // No file entry shares a path with a folder of the tree.
        let tree = atlas_walk::build_tree(&r.files, &[]);
        for m in &tree.modules {
            assert!(
                r.files.iter().all(|f| f.rel_path.as_os_str()
                    != std::ffi::OsStr::new(&m.path.display().to_string()))
            );
        }
        let mut paths = names(&r);
        paths.dedup();
        assert_eq!(paths.len(), r.files.len());
    }

    #[test]
    fn scoped_walk_of_real_files_matches_full_walk_and_has_no_link_flag() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "real/a.rs", b"a");
        symlink(d.path().join("real"), d.path().join("alias")).unwrap();
        let opts = WalkOptions::new(d.path());
        let full = walk(&opts);
        // Real files carry no link flag in either walk. A scoped walk does not
        // follow links (callers walk everything then); the full walk is what
        // `atlas-index` compares against, in its `update` tests.
        let part = atlas_walk::walk_paths(&opts, &[PathBuf::from("real")]);
        for f in &part.files {
            let g = find(&full, &f.rel_path.display().to_string());
            assert_eq!((f.flags, &f.link_target), (g.flags, &g.link_target));
            assert!(!f.flags.contains(NodeFlags::VIA_LINK));
        }
        assert!(
            find(&full, "alias/a.rs")
                .flags
                .contains(NodeFlags::VIA_LINK)
        );
    }

    #[test]
    fn loops_terminate() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), "a/f.rs", b"f");
        put(d.path(), "b/g.rs", b"g");
        symlink(d.path().join("a"), d.path().join("a/loop")).unwrap();
        symlink(d.path().join("b"), d.path().join("a/x")).unwrap();
        symlink(d.path().join("a"), d.path().join("b/y")).unwrap();
        symlink("self", d.path().join("self")).unwrap();
        let r = walk(&WalkOptions::new(d.path()));
        assert!(r.files.len() < 30, "{:?}", names(&r));
        assert!(find(&r, "a/loop").link_target.is_none());
        assert!(names(&r).contains(&"a/x/g.rs".to_string()));
    }

    #[test]
    fn links_to_ignored_or_pruned_paths_are_not_followed() {
        let d = tempfile::tempdir().unwrap();
        put(d.path(), ".gitignore", b"gen/\n*.log\n");
        put(d.path(), "gen/g.rs", b"g");
        put(d.path(), "x.log", b"l");
        put(d.path(), "node_modules/m/i.js", b"m");
        put(d.path(), "real/r.rs", b"r");
        symlink(d.path().join("gen"), d.path().join("l_gen")).unwrap();
        symlink(d.path().join("x.log"), d.path().join("l_log")).unwrap();
        symlink(d.path().join("node_modules/m"), d.path().join("l_nm")).unwrap();
        symlink(d.path().join("node_modules/m/i.js"), d.path().join("l_nmf")).unwrap();
        let r = walk(&WalkOptions::new(d.path()));
        assert_eq!(
            names(&r),
            [".gitignore", "l_gen", "l_log", "l_nm", "l_nmf", "real/r.rs"]
        );
        assert!(r.files.iter().all(|f| f.link_target.is_none()));
    }

    #[test]
    fn order_is_identical_across_threads() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..20 {
            put(d.path(), &format!("d{i}/f.rs"), b"f");
        }
        symlink(d.path().join("d3"), d.path().join("d0/link")).unwrap();
        symlink(d.path().join("d4/f.rs"), d.path().join("d5/fl.rs")).unwrap();
        let key = |t| {
            let r = walk(&WalkOptions {
                threads: t,
                ..WalkOptions::new(d.path())
            });
            r.files
                .iter()
                .map(|f| (f.rel_path.clone(), f.hash, f.size))
                .collect::<Vec<_>>()
        };
        let base = key(1);
        assert_eq!(base, key(8));
        assert_eq!(base, key(1));
    }
}
