use anyhow::{Result, bail};
use atlas_testrepos::manifest::Manifest;
use atlas_testrepos::repo::{self, Depth, Outcome, PinCheck, State};
use atlas_testrepos::target;
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Parser)]
#[command(
    name = "atlas-testrepos",
    version,
    about = "Fetch the Atlas test repositories at pinned commits"
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Fetch repositories (default: linux and ripgrep, the M0 set).
    Fetch {
        /// Repository names from the manifest.
        names: Vec<String>,
        /// Target folder. Else $ATLAS_TEST_REPOS, else the OS cache folder.
        #[arg(long)]
        dir: Option<PathBuf>,
        /// Fetch all twelve repositories.
        #[arg(long, conflicts_with = "names")]
        all: bool,
        /// History to fetch: a commit count or `full`. Default: the manifest's `history`, else 1.
        /// Deepens an existing checkout in place.
        #[arg(long)]
        history: Option<Depth>,
    },
    /// Show each repository's pinned commit, state and file count.
    List {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Check with `git ls-remote` that each pinned tag still points to the pinned commit.
    VerifyPins {
        /// Repository names; default all.
        names: Vec<String>,
    },
}

/// Roots of repositories the target folder must stay out of.
fn forbidden_roots(explicit: bool) -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(".."),
    ];
    // The folder the user is standing in only matters for a folder they chose themselves;
    // the default cache folder may legitimately sit under a git-managed home directory.
    if explicit
        && let Ok(out) = std::process::Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
        && out.status.success()
    {
        roots.push(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()));
    }
    roots
}

fn target_dir(flag: Option<&Path>) -> Result<PathBuf> {
    let dir = target::resolve_dir(flag, |k| std::env::var(k).ok())?;
    let explicit =
        flag.is_some() || std::env::var_os("ATLAS_TEST_REPOS").is_some_and(|v| !v.is_empty());
    target::refuse_inside(&dir, &forbidden_roots(explicit))?;
    Ok(dir)
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let manifest = Manifest::embedded()?;
    match cli.command {
        Cmd::Fetch {
            names,
            dir,
            all,
            history,
        } => {
            let dir = target_dir(dir.as_deref())?;
            let selected = manifest.select(&names, all)?;
            println!("target folder: {}", dir.display());
            let mut failed = 0;
            for r in &selected {
                if let Some(w) = &r.large {
                    println!("{}: warning: {w}", r.name);
                }
                let (depth, note) = r.resolve_depth(history, all);
                if let Some(n) = note {
                    println!("{}: note: {n}", r.name);
                }
                let start = Instant::now();
                match repo::fetch_at(r, &dir.join(&r.name), depth) {
                    Ok(Outcome::UpToDate) => {
                        let have = repo::present(&dir.join(&r.name))
                            .map(|p| p.label())
                            .unwrap_or_default();
                        println!("{}: up to date at {} ({have})", r.name, r.commit)
                    }
                    Ok(Outcome::Fetched) => println!(
                        "{}: fetched {} ({}) with history {depth} in {:.1} s",
                        r.name,
                        r.tag,
                        r.commit,
                        start.elapsed().as_secs_f64()
                    ),
                    Err(e) => {
                        failed += 1;
                        eprintln!("{}: FAILED: {e:#}", r.name);
                    }
                }
            }
            if names.is_empty() && !all {
                let others: Vec<_> = manifest
                    .repos
                    .iter()
                    .filter(|r| !r.m0)
                    .map(|r| r.name.as_str())
                    .collect();
                println!(
                    "not fetched: {}. Name them, or pass --all (chromium has over 500,000 files).",
                    others.join(", ")
                );
            }
            if failed > 0 {
                bail!("{failed} repositories failed");
            }
        }
        Cmd::List { dir } => {
            let dir = target_dir(dir.as_deref())?;
            println!("target folder: {}", dir.display());
            println!("{:<20} {:<42} state", "name", "pinned commit");
            for r in &manifest.repos {
                let path = dir.join(&r.name);
                let (label, extra) = match list_row(r, &path) {
                    Ok(row) => row,
                    Err(e) => (format!("error: {e:#}"), String::new()),
                };
                println!("{:<20} {:<42} {}{}", r.name, r.commit, label, extra);
            }
        }
        Cmd::VerifyPins { names } => {
            let selected = manifest.select(&names, names.is_empty())?;
            let mut bad = 0;
            for r in selected {
                match repo::verify_pin(r) {
                    Ok(PinCheck::Match) => {
                        println!("{:<20} {:<16} ok        {}", r.name, r.tag, r.commit)
                    }
                    Ok(PinCheck::Mismatch { remote }) => {
                        bad += 1;
                        println!(
                            "{:<20} {:<16} MISMATCH  manifest {} remote {remote}",
                            r.name, r.tag, r.commit
                        );
                    }
                    Ok(PinCheck::TagNotFound) => {
                        bad += 1;
                        println!("{:<20} {:<16} TAG NOT FOUND", r.name, r.tag);
                    }
                    Err(e) => {
                        bad += 1;
                        println!("{:<20} {:<16} ERROR     {e:#}", r.name, r.tag);
                    }
                }
            }
            if bad > 0 {
                bail!("{bad} pins did not verify; report to the orchestrator, do not edit the pin");
            }
        }
    }
    Ok(())
}

fn list_row(r: &atlas_testrepos::manifest::Repo, path: &Path) -> Result<(String, String)> {
    let st = repo::state_at(r, path, r.resolve_depth(None, false).0)?;
    let mut extra = String::new();
    if matches!(
        st,
        State::Ok | State::Dirty | State::WrongCommit { .. } | State::TooShallow { .. }
    ) {
        let c = repo::counts(path)?;
        extra = format!(", {} files", c.files);
        if let Ok(p) = repo::present(path) {
            extra += &format!(", {}", p.label());
        }
        if c.case_colliding_paths > 0 {
            extra += &format!(", {} paths differ only by case", c.case_colliding_paths);
        }
    }
    Ok((st.label(), extra))
}
