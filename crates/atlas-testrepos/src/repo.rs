//! Git operations on one fetched test repository. Shells out to the user's `git`
//! (a developer tool, not the product).

use crate::manifest::Repo;
use anyhow::{Context, Result, bail};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::Command;

/// How much history a checkout should have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    /// At least this many commits reachable from the pinned commit (or all, if fewer exist).
    Commits(u32),
    /// The whole history.
    Full,
}

impl std::str::FromStr for Depth {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        if s.eq_ignore_ascii_case("full") {
            return Ok(Depth::Full);
        }
        match s.parse::<u32>() {
            Ok(n) if n >= 1 => Ok(Depth::Commits(n)),
            _ => Err(format!(
                "{s:?} is not a commit count of 1 or more, or `full`"
            )),
        }
    }
}

impl std::fmt::Display for Depth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Depth::Commits(n) => write!(f, "{n}"),
            Depth::Full => f.write_str("full"),
        }
    }
}

/// History present in a checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Present {
    /// Commits reachable from `HEAD`.
    pub commits: u64,
    /// The history is cut off (a shallow clone).
    pub shallow: bool,
}

impl Present {
    pub fn satisfies(&self, want: Depth) -> bool {
        match want {
            Depth::Full => !self.shallow,
            Depth::Commits(n) => !self.shallow || self.commits >= u64::from(n),
        }
    }

    pub fn label(&self) -> String {
        let n = self.commits;
        let unit = if n == 1 { "commit" } else { "commits" };
        if self.shallow {
            format!("{n} {unit}, shallow")
        } else {
            format!("{n} {unit}, full history")
        }
    }
}

/// History present at `HEAD` of the checkout in `dir`.
pub fn present(dir: &Path) -> Result<Present> {
    let commits = text(git(dir, &["rev-list", "--count", "HEAD"])?)
        .parse()
        .context("reading the commit count")?;
    let shallow = text(git(dir, &["rev-parse", "--is-shallow-repository"])?) == "true";
    Ok(Present { commits, shallow })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Missing,
    NotARepo,
    Ok,
    /// `HEAD` is right but tracked files were modified.
    Dirty,
    WrongCommit {
        actual: String,
    },
    /// `HEAD` is right but the history is shorter than requested.
    TooShallow {
        have: u64,
    },
}

impl State {
    pub fn label(&self) -> String {
        match self {
            State::Missing => "missing".into(),
            State::NotARepo => "not a git repository".into(),
            State::Ok => "ok".into(),
            State::Dirty => "modified".into(),
            State::WrongCommit { actual } => format!("wrong commit ({actual})"),
            State::TooShallow { have } => format!("history too short ({have} commits)"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate,
    Fetched,
}

fn git_cmd(dir: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(var);
    }
    c.env("GIT_TERMINAL_PROMPT", "0");
    if let Some(d) = dir {
        c.arg("-C").arg(d);
    }
    c
}

fn run(mut cmd: Command) -> Result<Vec<u8>> {
    let out = cmd
        .output()
        .context("running git (is it installed and on PATH?)")?;
    if !out.status.success() {
        bail!(
            "git {:?} failed: {}",
            cmd.get_args().collect::<Vec<_>>(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut c = git_cmd(Some(dir));
    c.args(args);
    run(c)
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// Paths that differ only by case, grouped. Each group has two or more paths.
pub fn case_collisions(paths: &[String]) -> Vec<Vec<String>> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in paths {
        groups.entry(p.to_lowercase()).or_default().push(p.clone());
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

/// Tracked paths according to the index.
pub fn tracked_paths(dir: &Path) -> Result<Vec<String>> {
    let out = git(dir, &["ls-files", "-z"])?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect())
}

pub struct Counts {
    pub files: usize,
    /// Number of paths that share a case-insensitive name with another path.
    pub case_colliding_paths: usize,
}

pub fn counts(dir: &Path) -> Result<Counts> {
    let paths = tracked_paths(dir)?;
    let collisions: usize = case_collisions(&paths).iter().map(Vec::len).sum();
    Ok(Counts {
        files: paths.len(),
        case_colliding_paths: collisions,
    })
}

/// Local state at depth 1: any checkout at the pinned commit counts.
pub fn state(repo: &Repo, dir: &Path) -> Result<State> {
    state_at(repo, dir, Depth::Commits(1))
}

/// Local state only; never touches the network. `Ok` needs at least `depth` of history.
pub fn state_at(repo: &Repo, dir: &Path, depth: Depth) -> Result<State> {
    if !dir.exists() {
        return Ok(State::Missing);
    }
    if !dir.join(".git").exists() {
        return Ok(State::NotARepo);
    }
    let head = match git(dir, &["rev-parse", "--verify", "HEAD"]) {
        Ok(h) => text(h),
        Err(_) => return Ok(State::NotARepo),
    };
    if head != repo.commit {
        return Ok(State::WrongCommit { actual: head });
    }
    // On case-insensitive file systems colliding paths always show as modified; ignore those.
    let status = git(
        dir,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=no",
            "--no-renames",
        ],
    )?;
    let changed: Vec<String> = status
        .split(|b| *b == 0)
        .filter(|s| s.len() > 3)
        .map(|s| String::from_utf8_lossy(&s[3..]).into_owned())
        .collect();
    if !changed.is_empty() {
        let Ok(tracked) = tracked_paths(dir) else {
            return Ok(State::Dirty);
        };
        let colliding: HashSet<String> = case_collisions(&tracked).into_iter().flatten().collect();
        if !changed.iter().all(|p| colliding.contains(p)) {
            return Ok(State::Dirty);
        }
    }
    let have = present(dir)?;
    if have.satisfies(depth) {
        Ok(State::Ok)
    } else {
        Ok(State::TooShallow { have: have.commits })
    }
}

/// Fetch one repository to `dir` at the pinned commit with depth 1, and verify it.
pub fn fetch(repo: &Repo, dir: &Path) -> Result<Outcome> {
    fetch_at(repo, dir, Depth::Commits(1))
}

/// Fetch one repository to `dir` at the pinned commit with `depth` of history and verify it.
/// An existing checkout is deepened in place, never cloned again.
pub fn fetch_at(repo: &Repo, dir: &Path, depth: Depth) -> Result<Outcome> {
    if state_at(repo, dir, depth)? == State::Ok {
        return Ok(Outcome::UpToDate);
    }
    if dir.exists() && !dir.join(".git").exists() {
        let empty = std::fs::read_dir(dir)?.next().is_none();
        if !empty {
            bail!(
                "{} exists and is not an empty folder or a git checkout; not touching it",
                dir.display()
            );
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    if !dir.join(".git").exists() {
        let mut c = git_cmd(None);
        c.arg("init").arg("--quiet").arg(dir);
        run(c)?;
    }
    // Long paths: `linux` and `chromium` exceed the default Windows limit.
    git(dir, &["config", "core.longpaths", "true"])?;
    // Byte-exact checkouts: a global `core.autocrlf` would change file bytes
    // on Windows, and with them hashes and line counts (golden snapshots).
    git(dir, &["config", "core.autocrlf", "false"])?;
    let remote_exists = git(dir, &["remote", "get-url", "origin"]).is_ok();
    git(
        dir,
        &[
            "remote",
            if remote_exists { "set-url" } else { "add" },
            "origin",
            &repo.url,
        ],
    )?;
    let mut args: Vec<String> = vec!["fetch".into(), "--quiet".into()];
    match depth {
        Depth::Commits(n) => {
            // `--depth` would also cut a complete checkout down, so leave those alone.
            let complete = git(dir, &["rev-parse", "--verify", "HEAD"]).is_ok()
                && text(git(dir, &["rev-parse", "--is-shallow-repository"])?) == "false";
            if !complete {
                args.extend(["--depth".into(), n.to_string()]);
            }
        }
        // `--unshallow` is an error on a complete repository, so only pass it when shallow.
        Depth::Full => {
            let shallow = dir.join(".git").exists()
                && text(git(dir, &["rev-parse", "--is-shallow-repository"])?) == "true";
            if shallow {
                args.push("--unshallow".into());
            }
        }
    }
    args.extend(["--no-tags".into(), "origin".into(), repo.commit.clone()]);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    git(dir, &args).with_context(|| format!("fetching {} at {}", repo.name, repo.commit))?;
    git(
        dir,
        &[
            "-c",
            "advice.detachedHead=false",
            "checkout",
            "--quiet",
            "--force",
            "--detach",
            "FETCH_HEAD",
        ],
    )?;
    let actual = text(git(dir, &["rev-parse", "HEAD"])?);
    if actual != repo.commit {
        bail!(
            "{}: checkout is at {actual} but the manifest pins {} (expected {})",
            repo.name,
            repo.tag,
            repo.commit
        );
    }
    Ok(Outcome::Fetched)
}

/// What `git ls-remote` says a tag points to.
#[derive(Debug, PartialEq, Eq)]
pub enum PinCheck {
    Match,
    Mismatch { remote: String },
    TagNotFound,
}

/// Parse `ls-remote` output for a tag, preferring the dereferenced (`^{}`) line.
pub fn parse_ls_remote(output: &str, tag: &str, expected: &str) -> PinCheck {
    let plain = format!("refs/tags/{tag}");
    let peeled = format!("refs/tags/{tag}^{{}}");
    let mut direct = None;
    let mut deref = None;
    for line in output.lines() {
        if let Some((id, name)) = line.split_once('\t') {
            if name == peeled {
                deref = Some(id.to_string());
            } else if name == plain {
                direct = Some(id.to_string());
            }
        }
    }
    match deref.or(direct) {
        None => PinCheck::TagNotFound,
        Some(id) if id == expected => PinCheck::Match,
        Some(id) => PinCheck::Mismatch { remote: id },
    }
}

pub fn verify_pin(repo: &Repo) -> Result<PinCheck> {
    let mut c = git_cmd(None);
    let plain = format!("refs/tags/{}", repo.tag);
    let peeled = format!("{plain}^{{}}");
    c.args(["ls-remote", &repo.url, &plain, &peeled]);
    let out = text(run(c)?);
    Ok(parse_ls_remote(&out, &repo.tag, &repo.commit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collisions_group_case_variants() {
        let paths: Vec<String> = ["a/B.h", "a/b.h", "a/c.h", "x/Y", "x/y", "x/Y2"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let groups = case_collisions(&paths);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups.iter().map(Vec::len).sum::<usize>(), 4);
    }

    #[test]
    fn ls_remote_prefers_peeled_line() {
        let out = "aaa\trefs/tags/1.0\nbbb\trefs/tags/1.0^{}\n";
        assert_eq!(parse_ls_remote(out, "1.0", "bbb"), PinCheck::Match);
        assert_eq!(
            parse_ls_remote(out, "1.0", "aaa"),
            PinCheck::Mismatch {
                remote: "bbb".into()
            }
        );
        assert_eq!(
            parse_ls_remote("ccc\trefs/tags/2.0\n", "2.0", "ccc"),
            PinCheck::Match
        );
        assert_eq!(parse_ls_remote("", "1.0", "aaa"), PinCheck::TagNotFound);
    }
}
