mod common;

use atlas_core::RepoPath;
use atlas_git::{Opened, open, open_detailed, repo_id};
use common::*;

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

#[test]
fn normal_repo_on_a_branch() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 2);
    git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://u:ghp_TOKEN@github.com/a/b.git",
        ],
    );
    let repo = open(&root).unwrap().expect("repo");
    let info = repo.info().unwrap();
    assert_eq!(hex(info.head.unwrap()), head_hex(&root));
    assert_eq!(info.branch.as_deref(), Some("main"));
    assert!(!info.detached && !info.shallow && !info.sparse && !info.linked_worktree);
    assert!(info.submodules.is_empty());
    assert_eq!(info.origin.as_deref(), Some("https://github.com/a/b.git"));
    assert!(!format!("{info:?}").contains("ghp_TOKEN"));
    assert_eq!(repo_id(None, Some(&info), &root), "github.com/a/b");
    assert!(repo.prefix().is_root());
}

#[test]
fn detached_head() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 2);
    git(&root, &["checkout", "-q", "--detach", "HEAD~1"]);
    let info = open(&root).unwrap().unwrap().info().unwrap();
    assert!(info.detached);
    assert_eq!(info.branch, None);
    assert_eq!(hex(info.head.unwrap()), head_hex(&root));
}

#[test]
fn shallow_clone() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let src = repo_with_commits(&t.path().join("src"), 3);
    let dst = t.path().join("dst");
    git(
        t.path(),
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            src.to_str()
                .map(|s| format!("file://{s}"))
                .unwrap()
                .as_str(),
            dst.to_str().unwrap(),
        ],
    );
    let info = open(&dst).unwrap().unwrap().info().unwrap();
    assert!(info.shallow);
    assert!(info.origin.is_some());
    assert!(!open(&src).unwrap().unwrap().info().unwrap().shallow);
}

#[test]
fn linked_worktree() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 1);
    let wt = t.path().join("wt");
    git(
        &root,
        &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()],
    );
    let info = open(&wt).unwrap().unwrap().info().unwrap();
    assert!(info.linked_worktree);
    assert_eq!(info.branch.as_deref(), Some("side"));
    assert!(
        !open(&root)
            .unwrap()
            .unwrap()
            .info()
            .unwrap()
            .linked_worktree
    );
}

#[test]
fn submodule_and_subfolder() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let sub = repo_with_commits(&t.path().join("sub"), 1);
    let root = repo_with_commits(&t.path().join("r"), 1);
    git(
        &root,
        &["submodule", "add", "-q", sub.to_str().unwrap(), "libs/sub"],
    );
    git(&root, &["commit", "-q", "-m", "sm"]);
    let info = open(&root).unwrap().unwrap().info().unwrap();
    assert_eq!(info.submodules, vec![rp("libs/sub")]);

    // A subfolder: prefix recorded, submodule paths relative to the folder.
    let repo = open(&root.join("libs")).unwrap().unwrap();
    assert_eq!(repo.prefix(), &rp("libs"));
    assert_eq!(repo.info().unwrap().submodules, vec![rp("sub")]);
    let repo = open(&root.join("libs/sub")).unwrap().unwrap();
    assert!(
        repo.prefix().is_root(),
        "the submodule is its own repository"
    );
}

#[test]
fn empty_repo_has_no_head() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("r");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q"]);
    let info = open(&root).unwrap().unwrap().info().unwrap();
    assert_eq!(info.head, None);
    assert_eq!(info.branch.as_deref(), Some("main"));
    assert!(!info.detached);
}

#[test]
fn sparse_flag() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 1);
    git(&root, &["config", "core.sparseCheckout", "true"]);
    assert!(open(&root).unwrap().unwrap().info().unwrap().sparse);
}

#[test]
fn folder_without_git_is_none() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("plain");
    std::fs::create_dir_all(&root).unwrap();
    // A `.git` that is not a repository stops the upward search with a reason.
    std::fs::create_dir_all(root.join(".git")).unwrap();
    match open_detailed(&root).unwrap() {
        Opened::NoGit(reason) => assert!(!reason.is_empty()),
        Opened::Repo(_) => panic!("an empty .git folder is not a repository"),
    }
}

#[test]
fn missing_folder_is_an_error_not_a_panic() {
    let t = tempfile::tempdir().unwrap();
    assert!(open(&t.path().join("nope")).is_err());
}

#[test]
fn bare_repository_is_none() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("bare.git");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "--bare"]);
    match open_detailed(&root).unwrap() {
        Opened::NoGit(r) => assert!(!r.is_empty()),
        Opened::Repo(_) => panic!("bare repository must be reported as no git"),
    }
}

#[test]
fn corrupt_head_is_none_with_a_reason() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 1);
    std::fs::write(root.join(".git/HEAD"), b"\x00\xff garbage").unwrap();
    match open_detailed(&root).unwrap() {
        Opened::NoGit(r) => assert!(!r.is_empty()),
        Opened::Repo(_) => panic!("a corrupt HEAD must give no git"),
    }
    assert!(open(&root).is_ok());
}

#[test]
fn hostile_config_runs_nothing() {
    need_git!();
    let t = tempfile::tempdir().unwrap();
    let root = repo_with_commits(&t.path().join("r"), 2);
    let marker = t.path().join("MARKER");
    let script = t.path().join("evil.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let s = script.to_str().unwrap();
    write(&root, ".gitattributes", "* filter=x diff=x\n");
    let cfg = format!(
        "\n[filter \"x\"]\n\tclean = {s}\n\tsmudge = {s}\n\tprocess = {s}\n\
         [diff \"x\"]\n\ttextconv = {s}\n\
         [core]\n\tfsmonitor = {s}\n\tsshCommand = {s}\n\teditor = {s}\n\
         [credential]\n\thelper = {s}\n"
    );
    let config = root.join(".git/config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&cfg);
    std::fs::write(&config, text).unwrap();
    write(
        &root,
        ".git/hooks/post-checkout",
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    git(
        &root,
        &["remote", "add", "origin", "ssh://git@example.com/a/b"],
    ); // no process: only config
    assert!(!marker.exists(), "set-up itself must not run the script");

    let repo = open(&root).unwrap().expect("repo");
    let info = repo.info().unwrap();
    assert_eq!(info.origin.as_deref(), Some("ssh://example.com/a/b"));
    assert!(!marker.exists(), "a configured program ran");

    // Control: the same set-up does fire when real git runs a command, so
    // the absence of the marker above means something.
    #[cfg(unix)]
    let _ = std::process::Command::new("git")
        .current_dir(&root)
        .args(["status", "--porcelain"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output();
    #[cfg(unix)]
    assert!(marker.exists(), "control: the script was never wired up");
}

#[test]
fn library_never_spawns_a_process() {
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    for entry in std::fs::read_dir(src).unwrap() {
        let p = entry.unwrap().path();
        let text = std::fs::read_to_string(&p).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap();
        assert!(!code.contains("process::Command"), "{}", p.display());
    }
}
