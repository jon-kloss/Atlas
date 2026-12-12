//! `layout-determinism`: index a repository twice from nothing, in separate
//! empty cache folders and with different thread counts, plan and survey the
//! layout each time, and compare the two personal lock files byte for byte
//! (SDD 23.1 M1 gate, 23.3). The BLAKE3 hash of the lock is in the report so
//! a Mac report and a Linux report on the same commit can be compared.
//!
//! Stage 2 (Place) is composed here from the stored graph, as the scene
//! stats example does: units and files from the graph, `plan_tree_named`,
//! `survey`, `Lock`, `save_personal`. Reports hold counts and hashes only:
//! never file names or paths (decision 0015).

use std::path::Path;
use std::process::Command;
use std::sync::atomic::AtomicBool;

use anyhow::{Context as _, Result, bail};
use atlas_core::{FileKind, MetricKey, NodeKind};
use atlas_graph::{Graph, Load, Store};
use atlas_index::{IndexOptions, index_cold};
use atlas_layout::districts::{Grouping, UnitRef};
use atlas_layout::lock_io::{personal_path, save_personal, shared_path};
use atlas_layout::model::{FileIn, Measure};
use atlas_layout::{Lock, plan_tree_named, survey};
use atlas_parse::{default_threads, resolve_threads};

use crate::{Budget, Comparison, Context, Measurement, Report, Suite};

pub struct LayoutDeterminism;

/// Test-only switch: run B's lock has one plot moved by one column.
pub const PERTURB_ENV: &str = "ATLAS_LAYOUT_DETERMINISM_PERTURB";

/// What one cold run produced.
#[derive(Debug, Clone)]
pub struct Placed {
    pub lock: Vec<u8>,
    pub plots: usize,
    pub files: usize,
    pub threads: usize,
}

/// Both runs and their verdict.
#[derive(Debug, Clone)]
pub struct Pair {
    pub a: Placed,
    pub b: Placed,
}

impl Pair {
    pub fn identical(&self) -> bool {
        self.a.lock == self.b.lock
    }
}

fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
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

/// Units and files of a stored graph, as the layout plans them.
fn place(graph: &Graph) -> Lock {
    let (mut units, mut files) = (Vec::new(), Vec::new());
    for ix in graph.nodes() {
        match graph.kind(ix) {
            NodeKind::Unit => units.push(UnitRef {
                id: graph.id(ix),
                root: graph.path(ix).to_vec(),
                role: None,
                name: graph.name(ix).to_owned(),
            }),
            NodeKind::File => {
                let asset = graph.subkind(ix).file_kind(NodeKind::File) == Some(FileKind::Asset);
                let measure = if asset {
                    Measure::AssetBytes(graph.metric(MetricKey::Bytes, ix).unwrap_or(1.0) as u64)
                } else {
                    Measure::Lines(graph.metric(MetricKey::Loc, ix).unwrap_or(0.0) as u32)
                };
                files.push(FileIn {
                    id: graph.id(ix),
                    measure,
                    first_commit: graph.metric(MetricKey::FirstCommitTime, ix).unwrap_or(0.0)
                        as i64,
                    path: graph.path(ix).to_vec(),
                });
            }
            _ => {}
        }
    }
    let plan = plan_tree_named(&files, &units, &Grouping::default(), "repository");
    Lock::from(&survey(&plan.tree))
}

/// One cold run: empty cache folder, index, place, read the personal lock back.
pub fn cold_run(repo: &Path, threads: usize, perturb: bool) -> Result<Placed> {
    let cache = tempfile::tempdir().context("cannot create a cache folder")?;
    let mut store = Store::create(&cache.path().join("index.sqlite"))
        .map_err(|e| anyhow::anyhow!("cannot create the index: {e}"))?;
    let opts = IndexOptions {
        threads,
        ..IndexOptions::new(repo)
    };
    index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false))
        .map_err(|e| anyhow::anyhow!("index failed: {e}"))?;
    let graph = Graph::load(&store, Load::Structure)
        .map_err(|e| anyhow::anyhow!("cannot load the graph: {e}"))?;
    let files = graph
        .nodes()
        .filter(|&ix| graph.kind(ix) == NodeKind::File)
        .count();
    let mut lock = place(&graph);
    if perturb {
        let Some(p) = lock.plots.first_mut() else {
            bail!("{PERTURB_ENV} is set but the layout has no plot to move");
        };
        p.col += 1;
    }
    let plots = lock.plots.len();
    save_personal(cache.path(), &lock).context("cannot write the lock")?;
    let bytes = std::fs::read(personal_path(cache.path())).context("cannot read the lock back")?;
    Ok(Placed {
        lock: bytes,
        plots,
        files,
        threads,
    })
}

/// Runs A then B (perturbing B's lock when asked).
pub fn run_pair(repo: &Path, threads_a: usize, threads_b: usize, perturb: bool) -> Result<Pair> {
    if threads_a == threads_b {
        bail!(
            "--threads-a and --threads-b resolve to the same count ({threads_a}); the runs must differ"
        );
    }
    if shared_path(repo).exists() {
        bail!("the repository holds a shared .atlas/layout.lock; the run would prove nothing");
    }
    let a = cold_run(repo, threads_a, false)?;
    let b = cold_run(repo, threads_b, perturb)?;
    Ok(Pair { a, b })
}

pub fn build_report(ctx: &Context, repo_name: &str, head: Option<&str>, pair: &Pair) -> Report {
    let mut r = ctx.new_report("layout-determinism");
    let identical = pair.identical();
    let (ha, hb) = (hash(&pair.a.lock), hash(&pair.b.lock));
    r.params = serde_json::json!({
        "repo": repo_name,
        "repo_head": head,
        "threads_a": pair.a.threads,
        "threads_b": pair.b.threads,
        "lock_blake3": ha,
        "lock_blake3_b": hb,
    });
    let budget = Budget {
        limit: 1.0,
        comparison: Comparison::Ge,
        source: "SDD 23.1 and 23.3: two cold runs give a byte-identical lock".into(),
    };
    let m =
        |id: &str, unit: &str, v: f64, b: Option<Budget>| Measurement::new(id, unit, v, b, None);
    r.measurements = vec![
        m(
            "lock_identical",
            "bool",
            f64::from(u8::from(identical)),
            Some(budget),
        ),
        m("lock_bytes", "bytes", pair.a.lock.len() as f64, None),
        m("plots", "count", pair.a.plots as f64, None),
        m("files", "count", pair.a.files as f64, None),
    ];
    r.notes.push(format!("lock_blake3 (run A) = {ha}"));
    if !identical {
        r.notes.push(format!("lock_blake3 (run B) = {hb}"));
    }
    r.notes.push(
        "Two cold index runs, each in its own empty cache folder, at different thread counts. \
         Equal hashes in reports from two systems are the cross-system evidence."
            .into(),
    );
    r
}

impl Suite for LayoutDeterminism {
    fn name(&self) -> &'static str {
        "layout-determinism"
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
            bail!("the layout-determinism suite needs --repo <folder>");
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
            .any(|m| m.id == "lock_identical" && m.verdict != crate::Verdict::Pass)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    fn git(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    /// A small repository with a few scripted commits.
    fn fixture() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q"]);
        for (i, (path, body)) in [
            ("src/a.rs", "fn a() {}\nfn b() {}\n"),
            ("src/b.rs", "fn c() {}\n"),
            ("docs/readme.md", "# hi\n"),
            ("tests/t.py", "def f():\n    pass\n"),
        ]
        .iter()
        .enumerate()
        {
            std::fs::create_dir_all(p.join(path).parent().unwrap()).unwrap();
            std::fs::write(p.join(path), body).unwrap();
            git(p, &["add", "-A"]);
            git(p, &["commit", "-q", "-m", &format!("c{i}")]);
        }
        d
    }

    #[test]
    fn two_cold_runs_agree_and_the_report_validates() {
        let d = fixture();
        let pair = run_pair(d.path(), 1, 3, false).unwrap();
        assert!(pair.identical());
        assert!(pair.a.plots >= 4);
        let ctx = Context::new("test").unwrap();
        let r = build_report(&ctx, "fixture", None, &pair);
        assert!(!LayoutDeterminism.failed(&r));
        let json = r.to_json().unwrap();
        assert!(!json.contains(&d.path().to_string_lossy().into_owned()));
        assert!(!json.contains("readme"));
        let back: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(back.suite, "layout-determinism");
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
            .find(|m| m.id == "lock_identical")
            .unwrap();
        assert_eq!(m.value, 0.0);
        assert_eq!(m.verdict, Verdict::Fail);
        assert!(LayoutDeterminism.failed(&r));
    }

    #[test]
    fn refuses_a_shared_lock() {
        let d = fixture();
        std::fs::create_dir_all(d.path().join(".atlas")).unwrap();
        std::fs::write(d.path().join(".atlas/layout.lock"), "x").unwrap();
        let e = run_pair(d.path(), 1, 2, false).unwrap_err().to_string();
        assert!(e.contains("shared"), "{e}");
    }

    #[test]
    fn equal_thread_counts_are_refused() {
        let d = fixture();
        assert!(run_pair(d.path(), 2, 2, false).is_err());
    }

    #[test]
    fn needs_a_repo() {
        let ctx = Context::new("test").unwrap();
        assert!(LayoutDeterminism.run(&ctx).is_err());
    }
}
