//! `index-links`: one cold index of a repository with references, the full-text
//! index and the resolve and measure stages, the pipeline `atlas index --links`
//! runs (story 34 of `docs/plan/m2-interface.md`, issue #476). It writes the
//! M2 gate's cold index row and index size row.
//!
//! - **Cold index with links** (SDD 19): wall time from an empty store to the
//!   connections found and measured, against 5 s. The SDD names 10,000 files;
//!   the gate reads the report nearest to that size and says the file count.
//! - **Peak memory** of the run (`peak_rss_mb`, no budget): `VmHWM` where the
//!   system has it (Linux), otherwise the largest resident size seen by a
//!   sampler every 25 ms (`params.peak_method`).
//! - **Index size** (decision 0041): the parse cache does not count. Below
//!   100 MB of source the ceiling is 100 MB of index; from 100 MB of source the
//!   index is at most 15% of the source. The verdict is inside the report
//!   (`index_bytes_without_parse_cache`); `params.size_rule` says which rule.
//!
//! Reports hold counts and sizes only: never file names or paths (decision
//! 0015). The store lives in a temporary folder that is removed afterwards.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use atlas_graph::Store;
use atlas_index::{IndexOptions, LinkOptions, index_cold, index_links};
use atlas_parse::{default_threads, resolve_threads};

use crate::{Budget, Comparison, Context, Measurement, Report, Suite};

pub struct IndexLinks;

/// SDD 19: cold index to full symbols and connections, seconds.
pub const BUDGET_S: f64 = 5.0;
/// The file count the SDD row is about.
pub const SDD_FILES: u64 = 10_000;
/// Decision 0041: below this much source the ceiling is absolute.
pub const SHARE_FROM_SOURCE_BYTES: u64 = 100_000_000;
/// Decision 0041: the absolute ceiling below 100 MB of source, bytes.
pub const CEILING_BYTES: u64 = 100_000_000;
/// Decision 0041, SDD 19: share of source from 100 MB of source.
pub const SHARE: f64 = 0.15;

/// What one run measured, before it becomes a report.
#[derive(Debug, Clone)]
pub struct Run {
    pub repo_name: String,
    pub repo_head: Option<String>,
    pub threads: usize,
    pub default_threads: bool,
    pub files: u64,
    pub source_bytes: u64,
    pub symbols: u64,
    pub edges: u64,
    pub index_s: f64,
    pub links_s: f64,
    pub total_s: f64,
    pub index_bytes: u64,
    pub parse_cache_bytes: u64,
    pub peak_rss_bytes: Option<u64>,
    pub peak_method: &'static str,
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

/// Peak resident bytes of this process from the system (Linux `VmHWM`).
fn vm_hwm() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb: u64 = s
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Resident bytes of this process by `ps` (macOS and other Unix).
fn ps_rss() -> Option<u64> {
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let kb: u64 = String::from_utf8(out.stdout).ok()?.trim().parse().ok()?;
    Some(kb * 1024)
}

/// Bytes of the index file and its sidecars.
fn index_file_bytes(index: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut name = index.as_os_str().to_owned();
            name.push(suffix);
            std::fs::metadata(name).map_or(0, |m| m.len())
        })
        .sum()
}

/// Bytes of the parse cache's pages, from SQLite's `dbstat`.
fn parse_cache_bytes(store: &Store) -> Result<u64> {
    // The table and its indexes (an automatic index counts too).
    let b: i64 = store
        .raw_connection()
        .query_row(
            "SELECT coalesce(sum(pgsize), 0) FROM dbstat WHERE name = 'parse_cache' \
             OR name IN (SELECT name FROM sqlite_master WHERE tbl_name = 'parse_cache')",
            [],
            |r| r.get(0),
        )
        .context("cannot read the parse cache size (dbstat)")?;
    Ok(b.max(0) as u64)
}

/// Runs the pipeline once in a fresh temporary cache folder.
pub fn measure(repo: &Path, threads: usize) -> Result<Run> {
    let cache = tempfile::tempdir().context("cannot create a cache folder")?;
    measure_at(repo, threads, &cache.path().join("index.sqlite"))
}

/// [`measure`] with the store at `path`. The size is read the way
/// `atlas index --json` reads it (bug #504): after the store is closed, so no
/// write-ahead log or shared-memory file is counted.
pub fn measure_at(repo: &Path, threads: usize, path: &Path) -> Result<Run> {
    let mut store =
        Store::create(path).map_err(|e| anyhow::anyhow!("cannot create the index: {e}"))?;
    let cancel = AtomicBool::new(false);

    // Without VmHWM: sample the resident size from a thread.
    let have_hwm = vm_hwm().is_some();
    let sampled = std::sync::Arc::new(AtomicU64::new(0));
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let sampler = (!have_hwm).then(|| {
        let (sampled, stop) = (sampled.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Some(b) = ps_rss() {
                    sampled.fetch_max(b, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        })
    });

    let started = Instant::now();
    let opts = IndexOptions {
        threads,
        text: true,
        refs: true,
        ..IndexOptions::new(repo)
    };
    let summary = index_cold(&opts, &mut store, &|_| {}, &cancel)
        .map_err(|e| anyhow::anyhow!("index failed: {e}"))?;
    let index_s = started.elapsed().as_secs_f64();
    let lopts = LinkOptions {
        threads,
        ..LinkOptions::new()
    };
    let links = index_links(&lopts, &mut store, &|_| {}, &cancel)
        .map_err(|e| anyhow::anyhow!("resolve failed: {e}"))?;
    let total_s = started.elapsed().as_secs_f64();

    stop.store(true, Ordering::Relaxed);
    if let Some(h) = sampler {
        let _ = h.join();
    }
    let (peak, method) = match vm_hwm() {
        Some(b) => (Some(b), "VmHWM"),
        None => {
            let b = sampled.load(Ordering::Relaxed);
            ((b > 0).then_some(b), "sampled ps rss every 25 ms")
        }
    };
    let parse_cache = parse_cache_bytes(&store)?;
    // Best effort: closing the store checkpoints too; a failure here must not
    // throw away a finished run.
    let _ = store
        .raw_connection()
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    drop(store);
    Ok(Run {
        repo_name: String::new(),
        repo_head: None,
        threads,
        default_threads: threads == default_threads(),
        files: summary.files,
        source_bytes: summary.source_bytes,
        symbols: summary.symbols,
        edges: links.edges,
        index_s,
        links_s: total_s - index_s,
        total_s,
        index_bytes: index_file_bytes(path),
        parse_cache_bytes: parse_cache,
        peak_rss_bytes: peak,
        peak_method: method,
    })
}

/// The size budget of decision 0041 for this much source: (limit in bytes,
/// rule name, source text).
pub fn size_budget(source_bytes: u64) -> (f64, &'static str, String) {
    if source_bytes >= SHARE_FROM_SOURCE_BYTES {
        (
            SHARE * source_bytes as f64,
            "share_15pct",
            "decision 0041: index without the parse cache at most 15% of source, from 100 MB of source"
                .into(),
        )
    } else {
        (
            CEILING_BYTES as f64,
            "absolute_100mb",
            "decision 0041: index without the parse cache at most 100 MB below 100 MB of source"
                .into(),
        )
    }
}

/// The report for a finished run. Pure, so the verdict logic is testable.
pub fn build_report(ctx: &Context, run: &Run) -> Report {
    let mut r = ctx.new_report("index-links");
    let without = run.index_bytes.saturating_sub(run.parse_cache_bytes);
    let (limit, rule, source) = size_budget(run.source_bytes);
    r.params = serde_json::json!({
        "repo": run.repo_name,
        "repo_head": run.repo_head,
        "threads": run.threads,
        "default_threads": run.default_threads,
        "files": run.files,
        "source_bytes": run.source_bytes,
        "size_rule": rule,
        "peak_method": run.peak_method,
    });
    let time_budget = run.default_threads.then(|| Budget {
        limit: BUDGET_S,
        comparison: Comparison::Le,
        source: "SDD 19: cold index to full symbols and connections, about 10,000 files".into(),
    });
    let m =
        |id: &str, unit: &str, v: f64, b: Option<Budget>| Measurement::new(id, unit, v, b, None);
    r.measurements = vec![
        m("cold_index_links_s", "s", run.total_s, time_budget),
        m("index_stage_s", "s", run.index_s, None),
        m("links_stage_s", "s", run.links_s, None),
        m("files", "count", run.files as f64, None),
        m("source_bytes", "bytes", run.source_bytes as f64, None),
        m("symbols", "count", run.symbols as f64, None),
        // All resolved edges, symbol grain included; not the file-to-file
        // connections the app's `open` example reports as `edges`.
        m("edges", "count", run.edges as f64, None),
        m("index_bytes", "bytes", run.index_bytes as f64, None),
        m(
            "parse_cache_bytes",
            "bytes",
            run.parse_cache_bytes as f64,
            None,
        ),
        m(
            "index_bytes_without_parse_cache",
            "bytes",
            without as f64,
            Some(Budget {
                limit,
                comparison: Comparison::Le,
                source,
            }),
        ),
        m(
            "index_share_without_parse_cache",
            "ratio",
            if run.source_bytes == 0 {
                0.0
            } else {
                without as f64 / run.source_bytes as f64
            },
            None,
        ),
    ];
    if let Some(b) = run.peak_rss_bytes {
        r.measurements
            .push(m("peak_rss_mb", "MB", b as f64 / 1_048_576.0, None));
    }
    r.notes.push(
        "`edges` counts every edge the resolve stage wrote (symbol grain); the `open` report's \
         `edges` counts file-to-file connections in the live graph, so the two differ."
            .into(),
    );
    r.notes.push(
        "One cold index in an empty temporary folder: walk, parse with references, full-text \
         index, then the resolve and measure stages (the pipeline of `atlas index --links`). \
         The history stage is not run. The harness cannot check the operating system's file \
         cache. Peak memory is of this whole process."
            .into(),
    );
    r.notes.push(format!(
        "Index size rule in force: {rule}. The parse cache is reported apart and does not count."
    ));
    r
}

impl Suite for IndexLinks {
    fn name(&self) -> &'static str {
        "index-links"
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
            bail!("the index-links suite needs --repo <folder>");
        };
        let repo = repo
            .canonicalize()
            .with_context(|| format!("repository folder {} not found", repo.display()))?;
        if !repo.is_dir() {
            bail!("--repo must be a folder");
        }
        let threads =
            resolve_threads(ctx.options.threads).map_err(|e| anyhow::anyhow!("--threads: {e}"))?;
        let mut run = measure(&repo, threads)?;
        run.repo_name = repo
            .file_name()
            .map_or_else(|| "repo".to_string(), |n| n.to_string_lossy().into_owned());
        run.repo_head = git_head(&repo);
        run.default_threads = ctx.options.threads == 0 || threads == default_threads();
        Ok(build_report(ctx, &run))
    }

    fn failed(&self, _report: &Report) -> bool {
        // A timing and a size, not a correctness check (decision 0011).
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    fn run(source: u64, index: u64, cache: u64, total_s: f64) -> Run {
        Run {
            repo_name: "demo".into(),
            repo_head: None,
            threads: 3,
            default_threads: true,
            files: 10_000,
            source_bytes: source,
            symbols: 5,
            edges: 5,
            index_s: total_s / 2.0,
            links_s: total_s / 2.0,
            total_s,
            index_bytes: index,
            parse_cache_bytes: cache,
            peak_rss_bytes: Some(512 << 20),
            peak_method: "VmHWM",
        }
    }

    fn get<'a>(r: &'a Report, id: &str) -> &'a Measurement {
        r.measurements.iter().find(|m| m.id == id).unwrap()
    }

    #[test]
    fn time_budget_is_five_seconds_and_needs_default_threads() {
        let ctx = Context::new("test").unwrap();
        let pass = build_report(&ctx, &run(1, 1, 0, 5.0));
        assert_eq!(get(&pass, "cold_index_links_s").verdict, Verdict::Pass);
        let fail = build_report(&ctx, &run(1, 1, 0, 5.1));
        assert_eq!(get(&fail, "cold_index_links_s").verdict, Verdict::Fail);
        let mut one = run(1, 1, 0, 1.0);
        one.default_threads = false;
        let r = build_report(&ctx, &one);
        assert_eq!(get(&r, "cold_index_links_s").verdict, Verdict::NoBudget);
    }

    #[test]
    fn small_source_has_the_absolute_ceiling_and_the_parse_cache_does_not_count() {
        let ctx = Context::new("test").unwrap();
        // 120 MB of index, 30 MB of it parse cache: 90 MB counts, so it passes.
        let r = build_report(&ctx, &run(50_000_000, 120_000_000, 30_000_000, 1.0));
        let m = get(&r, "index_bytes_without_parse_cache");
        assert_eq!(m.value, 90_000_000.0);
        assert_eq!(m.verdict, Verdict::Pass);
        assert_eq!(r.params["size_rule"], "absolute_100mb");
        let r = build_report(&ctx, &run(50_000_000, 131_000_000, 30_000_000, 1.0));
        assert_eq!(
            get(&r, "index_bytes_without_parse_cache").verdict,
            Verdict::Fail
        );
    }

    #[test]
    fn from_100_mb_of_source_the_share_applies() {
        let ctx = Context::new("test").unwrap();
        let src = 1_000_000_000;
        let r = build_report(&ctx, &run(src, 150_000_000, 10_000_000, 1.0));
        let m = get(&r, "index_bytes_without_parse_cache");
        assert_eq!(r.params["size_rule"], "share_15pct");
        assert_eq!(m.budget.as_ref().unwrap().limit, 150_000_000.0);
        assert_eq!(m.verdict, Verdict::Pass);
        let r = build_report(&ctx, &run(src, 161_000_000, 10_000_000, 1.0));
        assert_eq!(
            get(&r, "index_bytes_without_parse_cache").verdict,
            Verdict::Fail
        );
        assert!((get(&r, "index_share_without_parse_cache").value - 0.151).abs() < 1e-9);
    }

    #[test]
    fn size_is_the_closed_file_with_no_sidecars() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::create_dir_all(d.path().join("src")).unwrap();
        std::fs::write(
            d.path().join("src/lib.rs"),
            "pub fn a() { b(); }\npub fn b() {}\n",
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("index.sqlite");
        let run = measure_at(d.path(), 1, &path).unwrap();
        let on_disk = std::fs::metadata(&path).unwrap().len();
        assert_eq!(
            run.index_bytes, on_disk,
            "same figure as `atlas index --json`"
        );
        for s in ["-wal", "-shm"] {
            let mut n = path.as_os_str().to_owned();
            n.push(s);
            assert!(!std::path::Path::new(&n).exists(), "{s} left behind");
        }
        assert!(run.parse_cache_bytes <= run.index_bytes);
    }

    #[test]
    fn needs_a_repo() {
        let ctx = Context::new("test").unwrap();
        assert!(IndexLinks.run(&ctx).is_err());
    }

    #[test]
    fn smoke_on_a_fixture_leaks_no_path_or_name() {
        let d = tempfile::tempdir().unwrap();
        for (path, body) in [
            ("Cargo.toml", "[package]\nname = \"demo\"\n"),
            (
                "src/lib.rs",
                "pub mod secret_util;\npub fn run() { secret_util::help(); }\n",
            ),
            ("src/secret_util.rs", "pub fn help() {}\n"),
        ] {
            std::fs::create_dir_all(d.path().join(path).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(path), body).unwrap();
        }
        let mut ctx = Context::new("test").unwrap();
        ctx.options.repo = Some(d.path().to_path_buf());
        ctx.options.threads = 2;
        let r = IndexLinks.run(&ctx).unwrap();
        assert!(get(&r, "files").value >= 3.0);
        assert!(get(&r, "edges").value > 0.0);
        assert!(get(&r, "index_bytes").value > 0.0);
        assert_eq!(
            get(&r, "index_bytes_without_parse_cache").verdict,
            Verdict::Pass
        );
        let json = r.to_json().unwrap();
        assert!(!json.contains("secret_util"));
        let full = d.path().canonicalize().unwrap();
        assert!(!json.contains(&full.to_string_lossy().into_owned()));
        let back: Report = serde_json::from_str(&json).unwrap();
        assert_eq!(back.suite, "index-links");
    }
}
