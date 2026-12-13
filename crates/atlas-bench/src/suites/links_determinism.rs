//! `links-determinism`: index a repository twice from nothing with links and
//! measures on, in separate empty cache folders and with different thread
//! counts, and compare the canonical graph dump of the two runs byte for
//! byte (SDD 23.3, story #317). The BLAKE3 hash of the dump is in the report
//! so a Mac report and a Linux report on the same commit can be compared; it
//! is the `digest` of the golden snapshot when the repository is at its pin
//! and was fetched at the default history depth.
//!
//! The pipeline is the one `atlas index <repo> --links` runs: the cold
//! index with references and the full-text index, then the resolve stage
//! with the measure stage. Reports hold counts and hashes only: never file
//! names or paths (decision 0015).

use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use anyhow::{Context as _, Result, bail};
use atlas_graph::Store;
use atlas_index::{IndexOptions, LinkOptions, dump_string, index_cold, index_links};
use atlas_parse::{default_threads, resolve_threads};

use crate::{Budget, Comparison, Context, Measurement, Report, Suite};

pub struct LinksDeterminism;

/// Test-only switch: run B's dump has one line changed.
pub const PERTURB_ENV: &str = "ATLAS_LINKS_DETERMINISM_PERTURB";

/// What one cold run produced.
#[derive(Debug, Clone)]
pub struct Run {
    pub dump: String,
    pub threads: usize,
    pub files: u64,
    pub edges: u64,
    pub sites: u64,
    pub unresolved: u64,
    pub cycles: u64,
    pub unused_files: u64,
}

/// Both runs.
#[derive(Debug, Clone)]
pub struct Pair {
    pub a: Run,
    pub b: Run,
}

impl Pair {
    pub fn identical(&self) -> bool {
        self.a.dump == self.b.dump
    }
}

fn hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn git_head(repo: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (s.len() == 40).then_some(s)
}

/// One cold run: empty store, index with references, resolve, measure, dump.
pub fn cold_run(repo: &Path, threads: usize, perturb: bool) -> Result<Run> {
    let cache = tempfile::tempdir().context("cannot create a cache folder")?;
    let mut store = Store::create(&cache.path().join("index.sqlite"))
        .map_err(|e| anyhow::anyhow!("cannot create the index: {e}"))?;
    let cancel = AtomicBool::new(false);
    let opts = IndexOptions {
        threads,
        text: true,
        refs: true,
        ..IndexOptions::new(repo)
    };
    index_cold(&opts, &mut store, &|_| {}, &cancel)
        .map_err(|e| anyhow::anyhow!("index failed: {e}"))?;
    let lopts = LinkOptions {
        threads,
        ..LinkOptions::new()
    };
    let l = index_links(&lopts, &mut store, &|_| {}, &cancel)
        .map_err(|e| anyhow::anyhow!("resolve failed: {e}"))?;
    let mut dump = dump_string(&store).map_err(|e| anyhow::anyhow!("cannot dump: {e}"))?;
    if perturb {
        dump.push_str("perturbed\n");
    }
    let m = l.measure.as_ref();
    Ok(Run {
        dump,
        threads,
        files: l.files,
        edges: l.edges,
        sites: l.sites,
        unresolved: l.unresolved,
        cycles: m.map_or(0, |m| m.cycles),
        unused_files: m.map_or(0, |m| m.unused_files),
    })
}

/// Runs A then B (perturbing B when asked).
pub fn run_pair(repo: &Path, threads_a: usize, threads_b: usize, perturb: bool) -> Result<Pair> {
    if threads_a == threads_b {
        bail!(
            "--threads-a and --threads-b resolve to the same count ({threads_a}); the runs must differ"
        );
    }
    let a = cold_run(repo, threads_a, false)?;
    let b = cold_run(repo, threads_b, perturb)?;
    Ok(Pair { a, b })
}

pub fn build_report(ctx: &Context, repo_name: &str, head: Option<&str>, pair: &Pair) -> Report {
    let mut r = ctx.new_report("links-determinism");
    let identical = pair.identical();
    let (ha, hb) = (hash(&pair.a.dump), hash(&pair.b.dump));
    r.params = serde_json::json!({
        "repo": repo_name,
        "repo_head": head,
        "threads_a": pair.a.threads,
        "threads_b": pair.b.threads,
        "dump_blake3": ha,
        "dump_blake3_b": hb,
    });
    let budget = Budget {
        limit: 1.0,
        comparison: Comparison::Ge,
        source: "SDD 23.3: two cold runs with links give a byte-identical graph dump".into(),
    };
    let m =
        |id: &str, unit: &str, v: f64, b: Option<Budget>| Measurement::new(id, unit, v, b, None);
    r.measurements = vec![
        m(
            "dump_identical",
            "bool",
            f64::from(u8::from(identical)),
            Some(budget),
        ),
        m("dump_bytes", "bytes", pair.a.dump.len() as f64, None),
        m("files", "count", pair.a.files as f64, None),
        m("edges", "count", pair.a.edges as f64, None),
        m("sites", "count", pair.a.sites as f64, None),
        m("unresolved", "count", pair.a.unresolved as f64, None),
        m("cycles", "count", pair.a.cycles as f64, None),
        m("unused_files", "count", pair.a.unused_files as f64, None),
    ];
    r.notes.push(format!("dump_blake3 (run A) = {ha}"));
    if !identical {
        r.notes.push(format!("dump_blake3 (run B) = {hb}"));
        if let Some((n, (x, y))) = pair
            .a
            .dump
            .lines()
            .zip(pair.b.dump.lines())
            .enumerate()
            .find(|(_, (x, y))| x != y)
        {
            // Line numbers only: the lines hold paths.
            r.notes.push(format!(
                "first differing dump line: {} ({} and {} bytes)",
                n + 1,
                x.len(),
                y.len()
            ));
        }
    }
    r.notes.push(
        "Two cold index runs with links and measures, each in its own empty cache folder, at \
         different thread counts. The dump is the one `atlas index --dump` writes; the history \
         stage is not run. Equal hashes in reports from two systems at the same commit and \
         history depth are the cross-system evidence."
            .into(),
    );
    r
}

impl Suite for LinksDeterminism {
    fn name(&self) -> &'static str {
        "links-determinism"
    }

    fn file_variant(&self, ctx: &Context) -> Option<String> {
        let name = ctx.options.repo.as_deref()?.canonicalize().ok()?;
        let name = name.file_name()?.to_string_lossy().to_lowercase();
        let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let clean: String = name.chars().map(|c| if ok(c) { c } else { '-' }).collect();
        (!clean.is_empty() && clean.len() <= 32).then_some(clean)
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let Some(repo) = ctx.options.repo.as_deref() else {
            bail!("the links-determinism suite needs --repo <folder>");
        };
        let repo = repo
            .canonicalize()
            .with_context(|| format!("repository folder {} not found", repo.display()))?;
        if !repo.is_dir() {
            bail!("--repo must be a folder");
        }
        let name = repo
            .file_name()
            .map_or_else(|| "repo".to_string(), |n| n.to_string_lossy().into_owned());
        let a = resolve_threads(ctx.options.threads_a.unwrap_or(1))
            .map_err(|e| anyhow::anyhow!("--threads-a: {e}"))?;
        let b = resolve_threads(
            ctx.options
                .threads_b
                .unwrap_or_else(|| default_threads().max(2)),
        )
        .map_err(|e| anyhow::anyhow!("--threads-b: {e}"))?;
        let perturb = std::env::var_os(PERTURB_ENV).is_some_and(|v| v == "1");
        let pair = run_pair(&repo, a, b, perturb)?;
        Ok(build_report(ctx, &name, git_head(&repo).as_deref(), &pair))
    }

    fn failed(&self, report: &Report) -> bool {
        report
            .measurements
            .iter()
            .any(|m| m.id == "dump_identical" && m.verdict != crate::Verdict::Pass)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    /// A small repository: two Rust files that call each other, a Python
    /// file and a README.
    fn fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for (path, body) in [
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            (
                "src/lib.rs",
                "pub mod util;\npub fn run() { util::help(); }\n",
            ),
            (
                "src/util.rs",
                "pub fn help() {}\npub fn other() { help(); }\n",
            ),
            ("tools/t.py", "def f():\n    g()\n\ndef g():\n    pass\n"),
            ("README.md", "# demo\n"),
        ] {
            std::fs::create_dir_all(p.join(path).parent().unwrap()).unwrap();
            std::fs::write(p.join(path), body).unwrap();
        }
        d
    }

    #[test]
    fn two_cold_runs_agree_and_the_report_validates() {
        let d = fixture();
        let pair = run_pair(d.path(), 1, 3, false).unwrap();
        assert!(pair.identical());
        assert!(pair.a.edges > 0, "the fixture must have edges");
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, "fixture", None, &pair);
        assert!(!LinksDeterminism.failed(&r));
        let json = r.to_json().unwrap();
        assert!(!json.contains(&d.path().to_string_lossy().into_owned()));
        assert!(!json.contains("util.rs"));
        let back: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(back.suite, "links-determinism");
    }

    #[test]
    fn an_injected_difference_fails_the_suite() {
        let d = fixture();
        let pair = run_pair(d.path(), 1, 2, true).unwrap();
        assert!(!pair.identical());
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, "fixture", None, &pair);
        let m = r
            .measurements
            .iter()
            .find(|m| m.id == "dump_identical")
            .unwrap();
        assert_eq!(m.value, 0.0);
        assert_eq!(m.verdict, Verdict::Fail);
        assert!(LinksDeterminism.failed(&r));
    }

    #[test]
    fn equal_thread_counts_are_refused() {
        let d = fixture();
        assert!(run_pair(d.path(), 2, 2, false).is_err());
    }

    #[test]
    fn needs_a_repo() {
        let ctx = Context::new("test").unwrap();
        assert!(LinksDeterminism.run(&ctx).is_err());
    }
}
