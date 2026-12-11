//! Builds small repositories by running the `git` binary (tests only).

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Skip a test with a printed reason when `git` is missing.
#[macro_export]
macro_rules! need_git {
    () => {
        if !common::git_available() {
            eprintln!("skipped: the git binary is not available");
            return;
        }
    };
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    git_env(dir, args, &[])
}

/// `git` with author and committer date both set to `secs` since the epoch.
#[allow(dead_code)]
pub fn git_at(dir: &Path, secs: i64, args: &[&str]) -> String {
    let date = format!("@{secs} +0000");
    git_env(
        dir,
        args,
        &[("GIT_AUTHOR_DATE", &date), ("GIT_COMMITTER_DATE", &date)],
    )
}

pub fn git_env(dir: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .envs(envs.iter().copied())
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

pub fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A repository with `n` commits, each adding `fN.txt`.
pub fn repo_with_commits(dir: &Path, n: usize) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    for i in 0..n {
        write(dir, &format!("f{i}.txt"), &format!("{i}\n"));
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", &format!("c{i}")]);
    }
    dir.canonicalize().unwrap()
}

/// A path git accepts as a URL or argument: no `\\?\` prefix, `/` separators.
pub fn plain(p: &Path) -> String {
    let s = p.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "/")
}

pub fn head_hex(dir: &Path) -> String {
    git(dir, &["rev-parse", "HEAD"])
}

pub fn hex(id: [u8; 20]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// Wire every program a repository can configure (filters, textconv,
/// fsmonitor, ssh, editor, credential helper, hooks) to a script that
/// creates the returned marker file. Unix only.
#[cfg(unix)]
#[allow(dead_code)]
pub fn make_hostile(root: &Path, scratch: &Path) -> PathBuf {
    let marker = scratch.join("MARKER");
    let script = scratch.join("evil.sh");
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
    write(root, ".gitattributes", "* filter=x diff=x\n");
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
        root,
        ".git/hooks/post-checkout",
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    git(
        root,
        &["remote", "add", "origin", "ssh://git@example.com/a/b"],
    ); // no process: only config
    marker
}
