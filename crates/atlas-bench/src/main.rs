//! `atlas-bench <suite> --host-label <label> [--out <dir>] [suite options]`
//!
//! Exit code: 0 whenever the suite ran and the report was written, even if a
//! measurement failed its budget (CI must not gate on timing, decision 0011).
//! Read the `PASS`/`FAIL` lines or the `verdict` fields before committing a report.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, bail};
use atlas_bench::suites::frame::features::FeatureSet;
use atlas_bench::suites::frame::{FrameMode, parse_mode, parse_size};
use atlas_bench::{Context, Verdict, suites};
use clap::Parser;

#[derive(Parser)]
#[command(version, about = "Atlas benchmark harness")]
struct Cli {
    /// Suite to run (see the list in the error message if unknown).
    suite: String,
    /// Label for this machine, 1 to 32 characters of a-z, 0-9 and '-'.
    /// Never the real hostname (decision 0015).
    #[arg(long)]
    host_label: String,
    /// Output folder. Default: docs/reports/m0 in the workspace when run inside it,
    /// otherwise the current folder.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Repository folder to measure (`index`, `layout-replay`, `accuracy`).
    #[arg(long)]
    repo: Option<PathBuf>,
    /// Worker threads (`index`, `index-links`). Left out, or 0 for `index`, means
    /// cores minus one, at least one; `index-links` refuses 0; above 256 is an error.
    #[arg(long)]
    threads: Option<usize>,
    /// Declare that the file cache was cold for this run (`index`): the first
    /// run since boot or a cache purge. The harness cannot check this.
    #[arg(long)]
    cold: bool,
    /// Name added to the report file, `<label>-<suite>-<run-id>.json` (`index`).
    /// Default: `cold` or `warm`.
    #[arg(long)]
    run_id: Option<String>,
    /// Buildings in the synthetic city (`frame`). Default 1000000.
    #[arg(long, value_parser = parse_buildings)]
    buildings: Option<u32>,
    /// Synthetic city seed, decimal or 0x hex (`frame`). Default: the
    /// generator's default seed.
    #[arg(long, value_parser = atlas_bench::parse_seed)]
    seed: Option<u64>,
    /// Surface size in physical pixels, WIDTHxHEIGHT (`frame`). Default 2560x1440.
    #[arg(long, value_parser = parse_size)]
    size: Option<(u32, u32)>,
    /// window, offscreen or both (`frame`). Default both.
    #[arg(long, value_parser = parse_mode)]
    mode: Option<FrameMode>,
    /// Frames per pass over the camera path (`frame`). Default 3600.
    #[arg(long, value_parser = parse_frames)]
    frames: Option<u32>,
    /// Worker threads of run A (`layout-determinism`, `links-determinism`). Default 1.
    #[arg(long)]
    threads_a: Option<usize>,
    /// Worker threads of run B (`layout-determinism`, `links-determinism`). Default: cores minus
    /// one, at least 2.
    #[arg(long)]
    threads_b: Option<usize>,
    /// Commits to replay, ending at HEAD (`layout-replay`). Default 500.
    #[arg(long)]
    commits: Option<usize>,
    /// Window in commits (`layout-replay`). Default 100 (the gate).
    #[arg(long)]
    window: Option<usize>,
    /// high, hdr, msaa or low (`frame`). Default: the renderer's (high). The
    /// report records what the device could do of it.
    #[arg(long, value_parser = atlas_bench::quality::parse_quality)]
    quality: Option<atlas_render::RenderQuality>,
    /// all (default), m0, or a comma list of shapes, floors, labels,
    /// theme-night, theme-blueprint, hdr, msaa, bloom, fades, pick, 2d
    /// (`frame`). m0 is the M0 workload on this build.
    #[arg(long, value_parser = FeatureSet::parse)]
    features: Option<FeatureSet>,
    /// Also run the workload once per feature switched off, once with the
    /// other theme and once as M0, offscreen, one report each (`frame`).
    #[arg(long)]
    ablate: bool,
    /// Files in the synthetic graph (`blast-radius`). Default 100000.
    #[arg(long)]
    files: Option<u32>,
    /// Dependency depth (`blast-radius`). Default 3.
    #[arg(long)]
    depth: Option<u32>,
    /// Queries per group of starts (`blast-radius`). Default 1000.
    #[arg(long)]
    queries: Option<usize>,
    /// Measure the graph in this index store instead of the synthetic one
    /// (`blast-radius`); compare the edges of this store instead of a fresh
    /// cold index (`accuracy`).
    #[arg(long)]
    store: Option<PathBuf>,
    /// SCIP index of the repository at the same commit (`accuracy`).
    #[arg(long)]
    scip: Option<PathBuf>,
    /// Only this language: rust, python or typescript (`accuracy`).
    #[arg(long)]
    lang: Option<String>,
    /// Write the first N false positives and false negatives per language
    /// and kind to a text file beside the report (`accuracy`).
    #[arg(long)]
    misses: Option<usize>,
    /// Largest SCIP index read, in bytes (`accuracy`). Default 2 GiB.
    #[arg(long)]
    scip_max_bytes: Option<u64>,
}

fn parse_buildings(v: &str) -> Result<u32, String> {
    atlas_bench::check_buildings(
        v.parse()
            .map_err(|_| format!("--buildings needs a whole number, got {v:?}"))?,
    )
}

fn parse_frames(v: &str) -> Result<u32, String> {
    atlas_bench::check_frames(
        v.parse()
            .map_err(|_| format!("--frames needs a whole number, got {v:?}"))?,
    )
}

/// A usage error: exit code 2, as for `atlas index`.
#[derive(Debug)]
struct Usage(&'static str);

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Usage {}

fn run() -> Result<()> {
    let cli = Cli::parse();
    if cli.threads == Some(0) && cli.suite == "index-links" {
        return Err(Usage(
            "--threads must be at least 1 (as for `atlas index`); leave it out for the default",
        )
        .into());
    }
    let mut ctx = Context::new(&cli.host_label)?;
    ctx.options = atlas_bench::Options {
        repo: cli.repo.clone(),
        threads: cli.threads.unwrap_or(0),
        cold: cli.cold,
        run_id: cli.run_id.clone(),
        out_dir: None,
        buildings: cli.buildings,
        seed: cli.seed,
        size: cli.size,
        mode: cli.mode,
        frames: cli.frames,
        threads_a: cli.threads_a,
        threads_b: cli.threads_b,
        commits: cli.commits,
        window: cli.window,
        quality: cli.quality,
        features: cli.features,
        ablate: cli.ablate,
        files: cli.files,
        depth: cli.depth,
        queries: cli.queries,
        store: cli.store.clone(),
        scip: cli.scip.clone(),
        lang: cli.lang.clone(),
        misses: cli.misses,
        scip_max_bytes: cli.scip_max_bytes,
    };
    let Some(suite) = suites::find(&cli.suite) else {
        let names: Vec<_> = suites::all().iter().map(|s| s.name()).collect();
        bail!(
            "unknown suite {:?}; available: {}",
            cli.suite,
            names.join(", ")
        );
    };
    let out = match cli.out {
        Some(p) => p,
        None => atlas_bench::default_out(&std::env::current_dir()?),
    };
    // Before the run, not after it: a bad folder must not cost a measurement.
    atlas_bench::ensure_writable_dir(&out)?;
    ctx.options.out_dir = Some(out.clone());
    let report = suite.run(&ctx)?;
    let path = report.write_variant(&out, suite.file_variant(&ctx).as_deref())?;
    for m in &report.measurements {
        let tag = match m.verdict {
            Verdict::Pass => "PASS",
            Verdict::Fail => "FAIL",
            Verdict::NoBudget => "----",
            Verdict::Inconclusive => "INCONCLUSIVE",
        };
        match m.error {
            Some(e) => println!("{tag} {} = {:.3} ± {e:.3} {}", m.id, m.value, m.unit),
            None => println!("{tag} {} = {:.3} {}", m.id, m.value, m.unit),
        }
    }
    println!("wrote {}", path.display());
    if suite.failed(&report) {
        bail!("{}: the check failed; see the report", suite.name());
    }
    Ok(())
}

/// `atlas-bench gate [--milestone m0|m1|m2] [--dir D] [--out F] [--hosts F] [--require-complete]`
#[derive(Parser)]
#[command(
    name = "atlas-bench gate",
    about = "Write the M0, M1 or M2 gate report from the report files"
)]
struct GateCli {
    /// Which gate: m0 (default), m1 or m2.
    #[arg(long, value_enum, default_value = "m0")]
    milestone: Milestone,
    /// Folder with the report files. Default: docs/reports/m0 (m1 or m2 with
    /// `--milestone`) in the workspace. The m2 gate reads sub-folders too.
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Output file; its folder must exist. Default: GATE.md inside --dir.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Host label to role mapping. Default: hosts.toml inside --dir.
    #[arg(long)]
    hosts: Option<PathBuf>,
    /// Exit non-zero when any required row is failing, inconclusive, not valid
    /// or missing without being an accepted gap (decision 0017).
    #[arg(long)]
    require_complete: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Milestone {
    M0,
    M1,
    M2,
}

fn run_gate() -> Result<ExitCode> {
    let cli = GateCli::parse_from(std::env::args().skip(1));
    let dir = match cli.dir {
        Some(d) => d,
        None => {
            let m0 = atlas_bench::default_out(&std::env::current_dir()?);
            match cli.milestone {
                Milestone::M0 => m0,
                Milestone::M1 if m0.ends_with("docs/reports/m0") => m0.with_file_name("m1"),
                Milestone::M2 if m0.ends_with("docs/reports/m0") => m0.with_file_name("m2"),
                Milestone::M1 | Milestone::M2 => anyhow::bail!(
                    "not inside the Atlas workspace; give the report folder with --dir"
                ),
            }
        }
    };
    let out_given = cli.out.is_some();
    let out = cli.out.unwrap_or_else(|| dir.join("GATE.md"));
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty())
        && !parent.is_dir()
    {
        let flag = if out_given { "--out" } else { "--dir" };
        anyhow::bail!("the folder for {flag} does not exist: {}", parent.display());
    }
    let (complete, summary) = match cli.milestone {
        Milestone::M0 => {
            let inputs = atlas_bench::gate::load(&dir, cli.hosts.as_deref())?;
            let gate = atlas_bench::gate::build(&inputs);
            for w in gate.warnings() {
                eprintln!("WARNING: {w}");
            }
            atlas_bench::gate::write(&gate, &out)?;
            (gate.is_complete(), gate.summary())
        }
        Milestone::M1 => {
            let inputs = atlas_bench::gate::m1::load(&dir, cli.hosts.as_deref())?;
            let gate = atlas_bench::gate::m1::build(&inputs);
            for w in gate.warnings() {
                eprintln!("WARNING: {w}");
            }
            atlas_bench::gate::m1::write(&gate, &out)?;
            (gate.is_complete(), gate.summary())
        }
        Milestone::M2 => {
            let inputs = atlas_bench::gate::m2::load(&dir, cli.hosts.as_deref())?;
            let gate = atlas_bench::gate::m2::build(&inputs);
            for w in gate.warnings() {
                eprintln!("WARNING: {w}");
            }
            atlas_bench::gate::m2::write(&gate, &out)?;
            (gate.is_complete(), gate.summary())
        }
    };
    println!("{summary}");
    println!("wrote {}", out.display());
    if cli.require_complete && !complete {
        eprintln!(
            "gate is not complete: failing, inconclusive, not valid or missing rows or unreadable report files remain"
        );
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

/// `atlas-bench findability check [--milestone m1|m3] [--dir D] [--repos R]`
#[derive(Parser)]
#[command(
    name = "atlas-bench findability",
    about = "Check the findability test kit: tasks, sheets and results"
)]
struct FindabilityCli {
    /// Only `check` exists.
    action: String,
    /// M1 uses decision 0042's single slot. M3 reports five slots without scoring.
    #[arg(long, default_value = "m1", value_parser = ["m1", "m3"])]
    milestone: String,
    /// The kit folder. Default: docs/reports/<milestone>/findability in the workspace.
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Folder the test repositories were fetched to (`atlas-testrepos fetch`):
    /// also confirm every target exists at the pinned commit.
    #[arg(long)]
    repos: Option<PathBuf>,
}

fn run_findability() -> Result<()> {
    use atlas_bench::findability;

    let cli = FindabilityCli::parse_from(std::env::args().skip(1));
    if cli.action != "check" {
        bail!(
            "unknown findability action {:?}; available: check",
            cli.action
        );
    }
    let dir = match cli.dir {
        Some(d) => d,
        None => {
            findability::kit_dir(&std::env::current_dir()?, &cli.milestone).ok_or_else(|| {
                anyhow::anyhow!("not inside the Atlas workspace; give the kit folder with --dir")
            })?
        }
    };
    let lines = if cli.milestone == "m3" {
        findability::m3::check(&dir, cli.repos.as_deref())?.lines()
    } else {
        findability::check(&dir, cli.repos.as_deref())?.lines()
    };
    for line in lines {
        println!("{line}");
    }
    println!("findability kit OK");
    Ok(())
}

/// `atlas-bench teaching check [--dir D] [--repos R]`
#[derive(Parser)]
#[command(
    name = "atlas-bench teaching",
    about = "Check the teaching task kit: tasks, answer keys, sheets and results (no pass rule)"
)]
struct TeachingCli {
    /// Only `check` exists.
    action: String,
    /// The kit folder. Default: docs/reports/teaching in the workspace.
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Folder the test repositories were fetched to (`atlas-testrepos fetch`):
    /// also confirm every answer key source, quote, path and symbol at the
    /// pinned commit.
    #[arg(long)]
    repos: Option<PathBuf>,
}

fn run_teaching() -> Result<()> {
    let cli = TeachingCli::parse_from(std::env::args().skip(1));
    if cli.action != "check" {
        bail!("unknown teaching action {:?}; available: check", cli.action);
    }
    let dir = match cli.dir {
        Some(d) => d,
        None => atlas_bench::teaching::default_dir(&std::env::current_dir()?).ok_or_else(|| {
            anyhow::anyhow!("not inside the Atlas workspace; give the kit folder with --dir")
        })?,
    };
    let summary = atlas_bench::teaching::check(&dir, cli.repos.as_deref())?;
    for line in summary.lines() {
        println!("{line}");
    }
    println!("teaching kit OK");
    Ok(())
}

/// A closed stdout or stderr pipe (`| head`) ends the program quietly with 141, not a panic (#389).
fn quiet_on_closed_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let p = info.payload();
        let msg = p
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| p.downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.starts_with("failed printing to std") {
            std::process::exit(141);
        }
        default(info);
    }));
}

fn main() -> ExitCode {
    quiet_on_closed_pipe();
    if std::env::args().nth(1).as_deref() == Some("teaching") {
        return match run_teaching() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("findability") {
        return match run_findability() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("gate") {
        return match run_gate() {
            Ok(code) => code,
            Err(e) => {
                eprintln!("error: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            if e.downcast_ref::<Usage>().is_some() {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
