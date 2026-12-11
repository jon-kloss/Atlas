//! `index`: walk, hash, tree-sitter parse and one symbol query per parsed file
//! on a repository (decision 0005, SDD 23.1). The 45 second budget applies only
//! when the repository is the pinned `linux` commit. Time as a share of the
//! budget is reported so later stages know how much room is left.
//!
//! Reports hold counts and timings only: never file contents, file names or
//! full paths. The repository is named by its folder's base name.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::{Context as _, Result, bail};
use atlas_parse::{ParseStats, Queries, default_threads, parse_all, resolve_threads};
use atlas_walk::{WalkOptions, WalkStats, walk};

use crate::{Budget, Comparison, Context, Measurement, Report, Suite};

pub struct Index;

/// SDD 19, decision 0005.
pub const BUDGET_S: f64 = 45.0;
/// Name of the pinned repository in `testdata/repos.toml`.
const PINNED_NAME: &str = "linux";

/// What one run measured, before it becomes a report.
#[derive(Debug, Clone)]
pub struct IndexRun {
    pub repo_name: String,
    pub repo_head: Option<String>,
    /// Head equals the pinned `linux` commit, so the budget applies.
    pub pinned: bool,
    pub threads: usize,
    /// Thread count is the default (cores minus one), as the gate requires.
    pub default_threads: bool,
    pub cold: bool,
    pub run_id: String,
    pub walk: WalkStats,
    pub parse: ParseStats,
    pub total_s: f64,
}

fn git_head(repo: &Path) -> Option<String> {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
    };
    // A subfolder of another repository must not borrow that repository's commit.
    if !git(&["rev-parse", "--show-prefix"])?.is_empty() {
        return None;
    }
    git(&["rev-parse", "HEAD"]).filter(|s| s.len() == 40)
}

fn pinned_commit() -> Result<String> {
    let manifest = atlas_testrepos::manifest::Manifest::embedded()?;
    Ok(manifest
        .get(PINNED_NAME)
        .context("the manifest has no linux entry")?
        .commit
        .clone())
}

/// The report for a finished run. Pure, so the verdict logic is testable.
pub fn build_report(ctx: &Context, run: &IndexRun) -> Report {
    let mut r = ctx.new_report("index");
    let w = &run.walk;
    let p = &run.parse;
    r.params = serde_json::json!({
        "repo": run.repo_name,
        "repo_head": run.repo_head,
        "pinned_linux": run.pinned,
        "threads": run.threads,
        "default_threads": run.default_threads,
        "cold": run.cold,
        "run_id": run.run_id,
        "files": w.files,
        "bytes": w.bytes,
        "per_lang": p.per_lang.iter().map(|(k, l)| (k.clone(), serde_json::json!({
            "files_parsed": l.files_parsed,
            "bytes": l.bytes,
            "symbols": l.symbols,
            "files_with_errors": l.files_with_errors,
        }))).collect::<serde_json::Map<_, _>>(),
    });
    let gate = run.pinned && run.cold && run.default_threads;
    let budget = gate.then(|| Budget {
        limit: BUDGET_S,
        comparison: Comparison::Le,
        source: "SDD 19 and decision 0005: pinned linux, cold".into(),
    });
    let walk_hash_s = w.walk_ms / 1e3;
    let parse_s = p.parse_ms / 1e3;
    let mb_per_s = if parse_s > 0.0 {
        p.bytes as f64 / 1e6 / parse_s
    } else {
        0.0
    };
    let m =
        |id: &str, unit: &str, v: f64, b: Option<Budget>| Measurement::new(id, unit, v, b, None);
    r.measurements = vec![
        m("index_total_s", "s", run.total_s, budget),
        m("walk_hash_s", "s", walk_hash_s, None),
        m("parse_s", "s", parse_s, None),
        m("budget_share", "ratio", run.total_s / BUDGET_S, None),
        m("files", "count", w.files as f64, None),
        m("files_parsed", "count", p.files_parsed as f64, None),
        m("files_skipped", "count", p.files_skipped as f64, None),
        m("bytes", "bytes", w.bytes as f64, None),
        m("bytes_parsed", "bytes", p.bytes as f64, None),
        m("symbols", "count", p.symbols as f64, None),
        m("mb_per_s", "MB/s", mb_per_s, None),
        m(
            "files_with_errors",
            "count",
            p.files_with_errors as f64,
            None,
        ),
        m("parse_timeouts", "count", p.timeouts as f64, None),
        m("parse_failures", "count", p.parse_failures as f64, None),
        m("read_errors", "count", p.read_errors as f64, None),
        m("walk_errors", "count", w.errors as f64, None),
    ];
    r.notes.push(format!(
        "Worker threads: {}{}.",
        run.threads,
        if run.default_threads {
            " (the default: logical cores minus one, at least one)"
        } else {
            " (set with --threads)"
        }
    ));
    r.notes.push(if gate {
        "Pinned linux commit, declared cold, default threads: the 45 s budget is applied.".into()
    } else {
        "No budget applied: it needs the pinned linux commit at a checkout root, --cold and the default thread count.".into()
    });
    r.notes.push(if run.cold {
        "Declared cold by the caller (--cold). The harness cannot verify the cache state.".into()
    } else {
        "Not declared cold: treat as a warm-cache run.".into()
    });
    r.notes.push(
        "Total is wall-clock for walk, hash, parse and query. `files` counts walk entries \
         (symlinks and unreadable files included); parsed files are `files_parsed`."
            .into(),
    );
    r
}

impl Suite for Index {
    fn name(&self) -> &'static str {
        "index"
    }

    fn file_variant(&self, ctx: &Context) -> Option<String> {
        Some(run_id(ctx))
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        crate::report::validate_run_id(&run_id(ctx))?;
        let Some(repo) = ctx.options.repo.as_deref() else {
            bail!("the index suite needs --repo <folder>");
        };
        let repo = repo
            .canonicalize()
            .with_context(|| format!("repository folder {} not found", repo.display()))?;
        if !repo.is_dir() {
            bail!("--repo must be a folder");
        }
        let repo_name = repo
            .file_name()
            .map_or_else(|| "repo".to_string(), |n| n.to_string_lossy().into_owned());
        let threads =
            resolve_threads(ctx.options.threads).map_err(|e| anyhow::anyhow!("--threads: {e}"))?;
        let repo_head = git_head(&repo);
        let pinned = repo_head.as_deref() == Some(pinned_commit()?.as_str());
        let queries = Queries::new().map_err(anyhow::Error::msg)?;

        let started = Instant::now();
        let mut opts = WalkOptions::new(&repo);
        opts.threads = threads;
        let walked = walk(&opts);
        let parse =
            parse_all(&walked.files, &repo, threads, &queries).map_err(anyhow::Error::msg)?;
        let total_s = started.elapsed().as_secs_f64();

        let run = IndexRun {
            repo_name,
            repo_head,
            pinned,
            threads,
            default_threads: ctx.options.threads == 0 || threads == default_threads(),
            cold: ctx.options.cold,
            run_id: run_id(ctx),
            walk: walked.stats,
            parse,
            total_s,
        };
        Ok(build_report(ctx, &run))
    }
}

fn run_id(ctx: &Context) -> String {
    ctx.options
        .run_id
        .clone()
        .unwrap_or_else(|| if ctx.options.cold { "cold" } else { "warm" }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Options, Verdict};

    fn run(pinned: bool, total_s: f64) -> IndexRun {
        IndexRun {
            repo_name: "linux".into(),
            repo_head: Some("abc".into()),
            pinned,
            threads: 3,
            default_threads: true,
            cold: true,
            run_id: "cold".into(),
            walk: WalkStats {
                files: 10,
                bytes: 1000,
                walk_ms: 500.0,
                ..WalkStats::default()
            },
            parse: ParseStats {
                files_parsed: 8,
                bytes: 800,
                parse_ms: 1500.0,
                ..ParseStats::default()
            },
            total_s,
        }
    }

    fn get<'a>(r: &'a Report, id: &str) -> &'a Measurement {
        r.measurements.iter().find(|m| m.id == id).unwrap()
    }

    #[test]
    fn budget_applies_only_to_the_pinned_commit() {
        let ctx = Context::new("test").unwrap();
        let pass = build_report(&ctx, &run(true, 44.9));
        assert_eq!(get(&pass, "index_total_s").verdict, Verdict::Pass);
        let fail = build_report(&ctx, &run(true, 45.1));
        assert_eq!(get(&fail, "index_total_s").verdict, Verdict::Fail);
        let edge = build_report(&ctx, &run(true, 45.0));
        assert_eq!(get(&edge, "index_total_s").verdict, Verdict::Pass);
        let other = build_report(&ctx, &run(false, 500.0));
        assert_eq!(get(&other, "index_total_s").verdict, Verdict::NoBudget);
        assert!(get(&other, "index_total_s").budget.is_none());
    }

    #[test]
    fn warm_or_non_default_threads_get_no_budget() {
        let ctx = Context::new("test").unwrap();
        let mut warm = run(true, 10.0);
        warm.cold = false;
        assert_eq!(
            get(&build_report(&ctx, &warm), "index_total_s").verdict,
            Verdict::NoBudget
        );
        let mut one = run(true, 10.0);
        one.default_threads = false;
        assert_eq!(
            get(&build_report(&ctx, &one), "index_total_s").verdict,
            Verdict::NoBudget
        );
    }

    #[test]
    fn bad_run_id_fails_before_measuring() {
        let mut ctx = Context::new("test").unwrap();
        ctx.options.repo = Some(".".into());
        ctx.options.run_id = Some("Bad_ID".into());
        let e = Index.run(&ctx).unwrap_err().to_string();
        assert!(e.contains("run id"), "{e}");
    }

    #[test]
    fn share_and_throughput() {
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, &run(true, 9.0));
        assert!((get(&r, "budget_share").value - 0.2).abs() < 1e-9);
        assert!((get(&r, "walk_hash_s").value - 0.5).abs() < 1e-9);
        assert!((get(&r, "mb_per_s").value - 800.0 / 1e6 / 1.5).abs() < 1e-12);
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn empty_run_has_finite_numbers() {
        let ctx = Context::new("test").unwrap();
        let mut run = run(false, 0.0);
        run.walk = WalkStats::default();
        run.parse = ParseStats::default();
        let r = build_report(&ctx, &run);
        assert_eq!(get(&r, "mb_per_s").value, 0.0);
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn needs_a_repo_and_names_the_run() {
        let mut ctx = Context::new("test").unwrap();
        assert!(Index.run(&ctx).is_err());
        assert_eq!(Index.file_variant(&ctx).as_deref(), Some("warm"));
        ctx.options = Options {
            cold: true,
            ..Options::default()
        };
        assert_eq!(Index.file_variant(&ctx).as_deref(), Some("cold"));
        ctx.options.run_id = Some("cold-1t".into());
        assert_eq!(Index.file_variant(&ctx).as_deref(), Some("cold-1t"));
    }

    #[test]
    fn runs_on_a_folder_and_leaks_no_path_or_content() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("secret_name.rs"),
            "fn very_secret_symbol() {}\n",
        )
        .unwrap();
        let mut ctx = Context::new("test").unwrap();
        ctx.options = Options {
            repo: Some(dir.path().to_path_buf()),
            threads: 2,
            ..Options::default()
        };
        let r = Index.run(&ctx).unwrap();
        assert_eq!(get(&r, "files_parsed").value, 1.0);
        assert_eq!(get(&r, "symbols").value, 1.0);
        assert_eq!(get(&r, "index_total_s").verdict, Verdict::NoBudget);
        let json = r.to_json().unwrap();
        assert!(!json.contains("very_secret_symbol"));
        assert!(!json.contains("secret_name"));
        let full = dir.path().canonicalize().unwrap();
        assert!(!json.contains(&full.to_string_lossy().into_owned()));
    }
}
