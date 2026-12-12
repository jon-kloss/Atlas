//! Changes between commits, composed renames, tree listing and blob reading
//! on generated repositories (story #78).

#[allow(dead_code)]
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use atlas_core::identity::{Known, Rename, Seen, assign_files};
use atlas_core::{AtlasError, NodeId, NodeKind, RepoPath};
use atlas_git::{
    FileChange, FileMode, GitRepo, TreeFile, changes_between, changes_between_with_similarity,
    first_parent_chain, list_tree, open, read_blob, renames_since,
};
use common::{git, git_at, write};

fn rp(s: &str) -> RepoPath {
    RepoPath::try_from(s).unwrap()
}

fn init(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    dir.canonicalize().unwrap()
}

/// Commit everything and return the new commit id.
fn commit(dir: &Path, msg: &str) -> [u8; 20] {
    git(dir, &["add", "-A"]);
    git_at(dir, 1_000, &["commit", "-q", "--allow-empty", "-m", msg]);
    id(&git(dir, &["rev-parse", "HEAD"]))
}

fn id(hex: &str) -> [u8; 20] {
    let mut out = [0u8; 20];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

fn blob_of(dir: &Path, rev_path: &str) -> [u8; 20] {
    id(&git(dir, &["rev-parse", rev_path]))
}

/// Text long enough for rename detection to recognise small edits.
fn body(tag: &str) -> String {
    (0..40).map(|i| format!("{tag} line {i}\n")).collect()
}

fn ren(from: &str, to: &str) -> Rename {
    Rename {
        from: rp(from),
        to: rp(to),
    }
}

fn repo(root: &Path) -> GitRepo {
    open(root).unwrap().expect("repo")
}

/// One file renamed, with `after` as its new content.
fn rename_fixture(t: &Path, after: &str) -> (PathBuf, [u8; 20], [u8; 20]) {
    let root = init(&t.join("r"));
    write(&root, "a.txt", &body("a"));
    write(&root, "keep.txt", &body("k"));
    let c1 = commit(&root, "one");
    git(&root, &["mv", "a.txt", "b.txt"]);
    write(&root, "b.txt", after);
    let c2 = commit(&root, "two");
    (root, c1, c2)
}

#[test]
fn pure_rename() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let (root, c1, c2) = rename_fixture(t.path(), &body("a"));
    let r = repo(&root);
    let blob = blob_of(&root, "HEAD:b.txt");
    assert_eq!(
        changes_between(&r, Some(c1), c2).unwrap(),
        vec![FileChange::Renamed {
            from: rp("a.txt"),
            to: rp("b.txt"),
            blob,
            modified: false
        }]
    );
    assert_eq!(
        renames_since(&r, c1, c2).unwrap(),
        vec![ren("a.txt", "b.txt")]
    );
}

#[test]
fn rename_with_a_small_edit() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let (root, c1, c2) = rename_fixture(t.path(), &(body("a") + "one more\n"));
    let r = repo(&root);
    let blob = blob_of(&root, "HEAD:b.txt");
    assert_eq!(
        changes_between(&r, Some(c1), c2).unwrap(),
        vec![FileChange::Renamed {
            from: rp("a.txt"),
            to: rp("b.txt"),
            blob,
            modified: true
        }]
    );
    assert_eq!(
        renames_since(&r, c1, c2).unwrap(),
        vec![ren("a.txt", "b.txt")]
    );
}

#[test]
fn rename_with_a_rewrite_is_delete_and_add() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let (root, c1, c2) = rename_fixture(t.path(), &body("zzz"));
    let r = repo(&root);
    let blob = blob_of(&root, "HEAD:b.txt");
    assert_eq!(
        changes_between(&r, Some(c1), c2).unwrap(),
        vec![
            FileChange::Deleted { path: rp("a.txt") },
            FileChange::Added {
                path: rp("b.txt"),
                blob
            },
        ]
    );
    assert!(renames_since(&r, c1, c2).unwrap().is_empty());
    // A looser threshold does pair them: this is how the measurement
    // counts renames that fell under git's default.
    let loose = changes_between_with_similarity(&r, Some(c1), c2, 0.0).unwrap();
    for bad in [f32::NAN, -0.1, 1.5] {
        assert!(matches!(
            changes_between_with_similarity(&r, Some(c1), c2, bad),
            Err(AtlasError::Invalid(_))
        ));
    }
    assert!(matches!(loose.as_slice(), [FileChange::Renamed { .. }]));
}

#[test]
fn case_only_rename() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "Readme.md", &body("r"));
    let c1 = commit(&root, "one");
    git(&root, &["mv", "Readme.md", "README.md"]);
    let c2 = commit(&root, "two");
    let r = repo(&root);
    assert_eq!(
        changes_between(&r, Some(c1), c2).unwrap(),
        vec![FileChange::Renamed {
            from: rp("Readme.md"),
            to: rp("README.md"),
            blob: blob_of(&root, "HEAD:README.md"),
            modified: false
        }]
    );
    assert_eq!(
        renames_since(&r, c1, c2).unwrap(),
        vec![ren("Readme.md", "README.md")]
    );
}

#[test]
fn folder_rename_is_one_rename_per_file() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "src/x/a.rs", &body("a"));
    write(&root, "src/x/b.rs", &body("b"));
    let c1 = commit(&root, "one");
    git(&root, &["mv", "src", "lib"]);
    let c2 = commit(&root, "two");
    let r = repo(&root);
    let changes = changes_between(&r, Some(c1), c2).unwrap();
    let pairs: Vec<(String, String)> = changes
        .iter()
        .map(|c| match c {
            FileChange::Renamed { from, to, .. } => {
                (from.display().to_string(), to.display().to_string())
            }
            other => panic!("not a rename: {other:?}"),
        })
        .collect();
    assert_eq!(
        pairs,
        [("src/x/a.rs", "lib/x/a.rs"), ("src/x/b.rs", "lib/x/b.rs")]
            .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    assert_eq!(
        renames_since(&r, c1, c2).unwrap(),
        vec![
            ren("src/x/a.rs", "lib/x/a.rs"),
            ren("src/x/b.rs", "lib/x/b.rs")
        ]
    );
}

/// a -> b -> c -> d over three commits, plus a file renamed and renamed
/// back, and one renamed and then deleted.
fn chain_fixture(t: &Path) -> (PathBuf, Vec<[u8; 20]>) {
    let root = init(&t.join("r"));
    write(&root, "a.txt", &body("a"));
    write(&root, "back.txt", &body("back"));
    write(&root, "gone.txt", &body("gone"));
    let c0 = commit(&root, "zero");
    git(&root, &["mv", "a.txt", "b.txt"]);
    git(&root, &["mv", "back.txt", "away.txt"]);
    git(&root, &["mv", "gone.txt", "going.txt"]);
    let c1 = commit(&root, "one");
    git(&root, &["mv", "b.txt", "c.txt"]);
    git(&root, &["mv", "away.txt", "back.txt"]);
    git(&root, &["rm", "-q", "going.txt"]);
    write(&root, "c.txt", &(body("a") + "edit\n"));
    let c2 = commit(&root, "two");
    git(&root, &["mv", "c.txt", "d.txt"]);
    let c3 = commit(&root, "three");
    (root, vec![c0, c1, c2, c3])
}

#[test]
fn rename_chain_across_three_commits_composes() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let (root, c) = chain_fixture(t.path());
    let r = repo(&root);
    assert_eq!(
        renames_since(&r, c[0], c[3]).unwrap(),
        vec![ren("a.txt", "d.txt")]
    );
    // From c1, `away.txt` went back to `back.txt`.
    assert_eq!(
        renames_since(&r, c[1], c[3]).unwrap(),
        vec![ren("away.txt", "back.txt"), ren("b.txt", "d.txt")]
    );
    assert!(renames_since(&r, c[3], c[3]).unwrap().is_empty());
    // Each step on its own.
    let step: Vec<Vec<FileChange>> = (0..3)
        .map(|i| changes_between(&r, Some(c[i]), c[i + 1]).unwrap())
        .collect();
    assert!(step[0].iter().any(|ch| matches!(ch,
        FileChange::Renamed { from, to, modified: false, .. } if *from == rp("a.txt") && *to == rp("b.txt"))));
    assert!(step[1].contains(&FileChange::Deleted {
        path: rp("going.txt")
    }));
    assert!(step[2].iter().any(|ch| matches!(ch,
        FileChange::Renamed { from, to, .. } if *from == rp("c.txt") && *to == rp("d.txt"))));
}

/// A name reused inside the range belongs to a new file: its later rename
/// must not carry the old file's id.
#[test]
fn reused_name_inside_the_range_is_not_the_old_file() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "x.txt", &body("x"));
    write(&root, "d.txt", &body("d"));
    let c0 = commit(&root, "zero");
    git(&root, &["mv", "x.txt", "z.txt"]);
    git(&root, &["rm", "-q", "d.txt"]);
    commit(&root, "x to z, d deleted");
    write(&root, "x.txt", &body("new x"));
    write(&root, "d.txt", &body("new d"));
    commit(&root, "new x and d");
    git(&root, &["mv", "x.txt", "y.txt"]);
    git(&root, &["mv", "d.txt", "e.txt"]);
    let c3 = commit(&root, "new x to y, new d to e");
    let r = repo(&root);
    assert_eq!(
        renames_since(&r, c0, c3).unwrap(),
        vec![ren("x.txt", "z.txt")]
    );
}

#[test]
fn swap_of_two_names() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "x.txt", &body("x"));
    write(&root, "y.txt", &body("y"));
    let c0 = commit(&root, "zero");
    // In one commit: git does no break detection, so both are modified.
    write(&root, "x.txt", &body("y"));
    write(&root, "y.txt", &body("x"));
    let c1 = commit(&root, "swap at once");
    let r = repo(&root);
    assert_eq!(
        changes_between(&r, Some(c0), c1).unwrap(),
        vec![
            FileChange::Modified {
                path: rp("x.txt"),
                blob: blob_of(&root, "HEAD:x.txt")
            },
            FileChange::Modified {
                path: rp("y.txt"),
                blob: blob_of(&root, "HEAD:y.txt")
            },
        ]
    );
    assert!(renames_since(&r, c0, c1).unwrap().is_empty());

    // Through a temporary name over three commits: composed, both move.
    git(&root, &["mv", "x.txt", "t.txt"]);
    commit(&root, "x to t");
    git(&root, &["mv", "y.txt", "x.txt"]);
    commit(&root, "y to x");
    git(&root, &["mv", "t.txt", "y.txt"]);
    let s3 = commit(&root, "t to y");
    assert_eq!(
        renames_since(&r, c1, s3).unwrap(),
        vec![ren("x.txt", "y.txt"), ren("y.txt", "x.txt")]
    );
}

#[test]
fn from_nothing_everything_is_added() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "b.txt", "b\n");
    write(&root, "a/z.txt", "z\n");
    let c = commit(&root, "one");
    let r = repo(&root);
    assert_eq!(
        changes_between(&r, None, c).unwrap(),
        vec![
            FileChange::Added {
                path: rp("a/z.txt"),
                blob: blob_of(&root, "HEAD:a/z.txt")
            },
            FileChange::Added {
                path: rp("b.txt"),
                blob: blob_of(&root, "HEAD:b.txt")
            },
        ]
    );
}

#[test]
fn diverged_commit_uses_a_direct_diff() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", &body("a"));
    write(&root, "m.txt", &body("m"));
    commit(&root, "base");
    git(&root, &["checkout", "-q", "-b", "side"]);
    git(&root, &["mv", "a.txt", "side.txt"]);
    let side = commit(&root, "side renames a");
    git(&root, &["checkout", "-q", "main"]);
    git(&root, &["mv", "a.txt", "main.txt"]);
    git(&root, &["mv", "m.txt", "m2.txt"]);
    let main = commit(&root, "main renames a and m");
    let r = repo(&root);
    // Branch switch from side to main: one diff between the two tips.
    assert_eq!(
        renames_since(&r, side, main).unwrap(),
        vec![ren("m.txt", "m2.txt"), ren("side.txt", "main.txt")]
    );
}

#[test]
fn ancestor_only_through_a_merge_uses_a_direct_diff() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", &body("a"));
    write(&root, "s.txt", &body("s"));
    commit(&root, "base");
    git(&root, &["checkout", "-q", "-b", "side"]);
    git(&root, &["mv", "s.txt", "s2.txt"]);
    let side = commit(&root, "side");
    git(&root, &["checkout", "-q", "main"]);
    git(&root, &["mv", "a.txt", "a2.txt"]);
    commit(&root, "main");
    git_at(&root, 1_000, &["merge", "-q", "--no-edit", "side"]);
    let head = id(&git(&root, &["rev-parse", "HEAD"]));
    let r = repo(&root);
    assert_eq!(
        renames_since(&r, side, head).unwrap(),
        vec![ren("a.txt", "a2.txt")]
    );
}

#[test]
fn unknown_commit_gives_no_renames() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let (root, _, c2) = rename_fixture(t.path(), &body("a"));
    let r = repo(&root);
    assert!(renames_since(&r, [0xab; 20], c2).unwrap().is_empty());
    // A blob id is not a commit either.
    let blob = blob_of(&root, "HEAD:b.txt");
    assert!(renames_since(&r, blob, c2).unwrap().is_empty());
}

#[test]
fn first_parent_chain_matches_git() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", "0\n");
    commit(&root, "c0");
    git(&root, &["checkout", "-q", "-b", "side"]);
    write(&root, "s.txt", "s\n");
    commit(&root, "s1");
    git(&root, &["checkout", "-q", "main"]);
    for i in 1..5 {
        write(&root, "a.txt", &format!("{i}\n"));
        commit(&root, &format!("c{i}"));
    }
    git_at(&root, 1_000, &["merge", "-q", "--no-edit", "side"]);
    write(&root, "a.txt", "last\n");
    let tip = commit(&root, "last");
    let r = repo(&root);
    for max in [0, 1, 3, 100] {
        let expected: Vec<[u8; 20]> = if max == 0 {
            Vec::new()
        } else {
            git(
                &root,
                &["rev-list", "--first-parent", "-n", &max.to_string(), "HEAD"],
            )
            .lines()
            .map(id)
            .collect()
        };
        assert_eq!(
            first_parent_chain(&r, tip, max).unwrap(),
            expected,
            "max {max}"
        );
    }
    assert_eq!(first_parent_chain(&r, tip, 100).unwrap().len(), 7);
}

/// Repository, old commit, new commit, renamed files as (old, new).
type Case = (
    PathBuf,
    [u8; 20],
    [u8; 20],
    Vec<(&'static str, &'static str)>,
);

/// The fixtures above fed into the identity rules: every renamed file keeps
/// its id with content hashes left out.
#[test]
fn renames_keep_ids_through_assign_files() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let mut cases: Vec<Case> = Vec::new();
    let (r1, a, b) = rename_fixture(&t.path().join("pure"), &body("a"));
    cases.push((r1, a, b, vec![("a.txt", "b.txt")]));
    let (r2, a, b) = rename_fixture(&t.path().join("edit"), &(body("a") + "x\n"));
    cases.push((r2, a, b, vec![("a.txt", "b.txt")]));
    let (r3, c) = chain_fixture(&t.path().join("chain"));
    cases.push((r3, c[0], c[3], vec![("a.txt", "d.txt")]));
    // Case-only and folder renames.
    let r4 = init(&t.path().join("case"));
    write(&r4, "Readme.md", &body("r"));
    write(&r4, "src/x/a.rs", &body("a"));
    write(&r4, "src/x/b.rs", &body("b"));
    let a = commit(&r4, "one");
    git(&r4, &["mv", "Readme.md", "README.md"]);
    git(&r4, &["mv", "src", "lib"]);
    let b = commit(&r4, "two");
    cases.push((
        r4,
        a,
        b,
        vec![
            ("Readme.md", "README.md"),
            ("src/x/a.rs", "lib/x/a.rs"),
            ("src/x/b.rs", "lib/x/b.rs"),
        ],
    ));

    for (root, old, new, renamed) in cases {
        let r = repo(&root);
        let known: Vec<Known> = list_tree(&r, old)
            .unwrap()
            .into_iter()
            .map(|f| Known {
                id: NodeId::derive(&f.path, "", NodeKind::File),
                path: f.path,
                content_hash: None, // only git's renames can carry the ids
            })
            .collect();
        let seen: Vec<Seen> = list_tree(&r, new)
            .unwrap()
            .into_iter()
            .map(|f| Seen {
                path: f.path,
                content_hash: None,
            })
            .collect();
        let renames = renames_since(&r, old, new).unwrap();
        let out = assign_files(&known, &seen, &renames, &|_| false);
        let id_at: BTreeMap<&RepoPath, NodeId> = seen
            .iter()
            .map(|s| &s.path)
            .zip(out.ids.iter().copied())
            .collect();
        for (from, to) in renamed {
            let old_id = known.iter().find(|k| k.path == rp(from)).unwrap().id;
            assert_eq!(
                id_at[&rp(to)],
                old_id,
                "{from} -> {to} in {}",
                root.display()
            );
        }
    }
}

#[test]
fn list_tree_at_head_equals_git_ls_files() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "a.txt", "a\n");
    write(&root, "dir/deep/b.bin", "\0\x01binary");
    write(&root, "run.sh", "#!/bin/sh\n");
    write(&root, "crlf.txt", "one\r\ntwo\r\n");
    git(&root, &["add", "-A"]);
    git(&root, &["update-index", "--chmod=+x", "run.sh"]);
    // A symbolic link and a submodule entry, made in the index so this
    // works on every platform.
    let link = {
        write(&root, ".tmp-link", "a.txt");
        let h = git(&root, &["hash-object", "-w", ".tmp-link"]);
        std::fs::remove_file(root.join(".tmp-link")).unwrap();
        h
    };
    git(
        &root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{link},link"),
        ],
    );
    git_at(&root, 1_000, &["commit", "-q", "-m", "files"]);
    let first = git(&root, &["rev-parse", "HEAD"]);
    git(
        &root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{first},vendor/sub"),
        ],
    );
    let head = commit(&root, "submodule");

    let r = repo(&root);
    let listed = list_tree(&r, head).unwrap();
    let expected: Vec<(String, String, String)> = git(&root, &["ls-files", "-s"])
        .lines()
        .map(|l| {
            let (meta, path) = l.split_once('\t').unwrap();
            let mut m = meta.split(' ');
            let mode = m.next().unwrap().to_string();
            let oid = m.next().unwrap().to_string();
            (path.to_string(), oid, mode)
        })
        .collect();
    let got: Vec<(String, String, String)> = listed
        .iter()
        .map(|f| {
            let mode = match f.mode {
                FileMode::Regular => "100644",
                FileMode::Executable => "100755",
                FileMode::Symlink => "120000",
                FileMode::Submodule => "160000",
            };
            (
                f.path.display().to_string(),
                common::hex(f.blob),
                mode.to_string(),
            )
        })
        .collect();
    assert_eq!(got, expected);
    for f in &listed {
        let size: u64 = if f.mode == FileMode::Submodule {
            0
        } else {
            git(&root, &["cat-file", "-s", &common::hex(f.blob)])
                .parse()
                .unwrap()
        };
        assert_eq!(f.size, size, "{}", f.path.display());
    }
    // Sorted by path bytes.
    let mut sorted = listed.clone();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    assert_eq!(listed, sorted);

    // Blob bytes are the stored bytes, CRLF and all.
    let mut buf = b"old".to_vec();
    let crlf: &TreeFile = listed.iter().find(|f| f.path == rp("crlf.txt")).unwrap();
    read_blob(&r, crlf.blob, &mut buf).unwrap();
    assert_eq!(buf, b"one\r\ntwo\r\n");
    let bin = listed
        .iter()
        .find(|f| f.path == rp("dir/deep/b.bin"))
        .unwrap();
    read_blob(&r, bin.blob, &mut buf).unwrap();
    assert_eq!(buf, b"\0\x01binary");
    // Not a blob, and missing.
    match read_blob(&r, head, &mut buf) {
        Err(AtlasError::Git(m)) => assert!(m.contains("not a blob"), "{m}"),
        other => panic!("expected an error, got {other:?}"),
    }
    assert!(read_blob(&r, [0xcd; 20], &mut buf).is_err());
}

#[test]
fn opened_subfolder_scopes_paths() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    write(&root, "sub/a.txt", &body("a"));
    write(&root, "sub/out.txt", &body("o"));
    write(&root, "in.txt", &body("i"));
    write(&root, "top.txt", &body("t"));
    let c1 = commit(&root, "one");
    git(&root, &["mv", "sub/a.txt", "sub/b.txt"]);
    git(&root, &["mv", "sub/out.txt", "out.txt"]);
    git(&root, &["mv", "in.txt", "sub/in.txt"]);
    git(&root, &["mv", "top.txt", "top2.txt"]);
    let c2 = commit(&root, "two");
    let r = repo(&root.join("sub"));
    assert_eq!(
        changes_between(&r, Some(c1), c2).unwrap(),
        vec![
            FileChange::Renamed {
                from: rp("a.txt"),
                to: rp("b.txt"),
                blob: blob_of(&root, "HEAD:sub/b.txt"),
                modified: false
            },
            FileChange::Added {
                path: rp("in.txt"),
                blob: blob_of(&root, "HEAD:sub/in.txt")
            },
            FileChange::Deleted {
                path: rp("out.txt")
            },
        ]
    );
    assert_eq!(
        renames_since(&r, c1, c2).unwrap(),
        vec![ren("a.txt", "b.txt")]
    );
    let paths: Vec<String> = list_tree(&r, c2)
        .unwrap()
        .iter()
        .map(|f| f.path.display().to_string())
        .collect();
    assert_eq!(paths, ["b.txt", "in.txt"]);
}

/// Every file under `dir` with its modification time and length.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, (std::time::SystemTime, u64)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let m = std::fs::symlink_metadata(e.path()).unwrap();
            if m.is_dir() {
                stack.push(e.path());
            }
            out.insert(e.path(), (m.modified().unwrap(), m.len()));
        }
    }
    out
}

#[test]
fn nothing_is_written_to_the_folder() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let (root, c) = chain_fixture(t.path());
    // Uncommitted state that a checkout or index refresh would disturb.
    write(&root, "d.txt", "local edit\n");
    write(&root, "untracked.txt", "u\n");
    let before = snapshot(&root);
    let r = repo(&root);
    changes_between(&r, None, c[3]).unwrap();
    changes_between(&r, Some(c[0]), c[3]).unwrap();
    changes_between_with_similarity(&r, Some(c[0]), c[3], 0.2).unwrap();
    renames_since(&r, c[0], c[3]).unwrap();
    renames_since(&r, c[3], c[0]).unwrap();
    first_parent_chain(&r, c[3], 10).unwrap();
    let mut buf = Vec::new();
    for commit in &c {
        for f in list_tree(&r, *commit).unwrap() {
            read_blob(&r, f.blob, &mut buf).unwrap();
        }
    }
    drop(r);
    assert_eq!(snapshot(&root), before);
}

#[cfg(unix)]
#[test]
fn hostile_config_runs_nothing() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = init(&t.path().join("r"));
    // History first, with the attributes committed, then the hostile
    // configuration (real git would run the filters while committing).
    write(&root, ".gitattributes", "* filter=x diff=x\n");
    write(&root, "a.txt", &body("a"));
    let c1 = commit(&root, "add");
    git(&root, &["mv", "a.txt", "b.txt"]);
    write(&root, "b.txt", &(body("a") + "x\n"));
    let c2 = commit(&root, "rename with an edit: blobs are compared");
    let marker = common::make_hostile(&root, t.path());
    assert!(!marker.exists(), "set-up itself must not run the script");

    let r = repo(&root);
    let changes = changes_between(&r, Some(c1), c2).unwrap();
    assert!(matches!(
        changes.as_slice(),
        [FileChange::Renamed { modified: true, .. }]
    ));
    assert_eq!(
        renames_since(&r, c1, c2).unwrap(),
        vec![ren("a.txt", "b.txt")]
    );
    let mut buf = Vec::new();
    for f in list_tree(&r, c2).unwrap() {
        read_blob(&r, f.blob, &mut buf).unwrap();
    }
    assert!(!marker.exists(), "a configured program ran");

    // Control: real git does run the script.
    let _ = std::process::Command::new("git")
        .current_dir(&root)
        .args(["status", "--porcelain"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output();
    assert!(marker.exists(), "control: the script was never wired up");
}
