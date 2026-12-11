//! `atlas-bench <suite> --host-label <label> [--out <dir>] [suite options]`
//!
//! Exit code: 0 whenever the suite ran and the report was written, even if a
//! measurement failed its budget (CI must not gate on timing, decision 0011).
//! Read the `PASS`/`FAIL` lines or the `verdict` fields before committing a report.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Result, bail};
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
    /// Repository folder to measure (`index`).
    #[arg(long)]
    repo: Option<PathBuf>,
    /// Worker threads (`index`). 0 (the default) means cores minus one, at least
    /// one; above 256 is an error.
    #[arg(long, default_value_t = 0)]
    threads: usize,
    /// Declare that the file cache was cold for this run (`index`): the first
    /// run since boot or a cache purge. The harness cannot check this.
    #[arg(long)]
    cold: bool,
    /// Name added to the report file, `<label>-<suite>-<run-id>.json` (`index`).
    /// Default: `cold` or `warm`.
    #[arg(long)]
    run_id: Option<String>,
    /// Buildings in the synthetic city (`frame`). Default 1000000.
    #[arg(long)]
    buildings: Option<u32>,
    /// Synthetic city seed, decimal or 0x hex (`frame`). Default: the
    /// generator's default seed.
    #[arg(long, value_parser = parse_seed)]
    seed: Option<u64>,
    /// Surface size in physical pixels, WIDTHxHEIGHT (`frame`). Default 2560x1440.
    #[arg(long, value_parser = parse_size)]
    size: Option<(u32, u32)>,
    /// window, offscreen or both (`frame`). Default both.
    #[arg(long, value_parser = parse_mode)]
    mode: Option<FrameMode>,
    /// Frames per pass over the camera path (`frame`). Default 3600.
    #[arg(long)]
    frames: Option<u32>,
}

/// Decimal, or hexadecimal with a `0x` prefix.
fn parse_seed(s: &str) -> Result<u64, String> {
    let t = s.replace('_', "");
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => t.parse(),
    }
    .map_err(|_| format!("invalid seed {s:?}: use a decimal or 0x hex number"))
}

/// `docs/reports/m0` under the workspace root containing `start`, if there is one.
fn default_out(start: &Path) -> PathBuf {
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file()
            && dir.join("crates").is_dir()
            && std::fs::read_to_string(&manifest).is_ok_and(|t| t.contains("[workspace]"))
        {
            return dir.join("docs/reports/m0");
        }
    }
    PathBuf::from(".")
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let mut ctx = Context::new(&cli.host_label)?;
    ctx.options = atlas_bench::Options {
        repo: cli.repo.clone(),
        threads: cli.threads,
        cold: cli.cold,
        run_id: cli.run_id.clone(),
        out_dir: None,
        buildings: cli.buildings,
        seed: cli.seed,
        size: cli.size,
        mode: cli.mode,
        frames: cli.frames,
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
        None => default_out(&std::env::current_dir()?),
    };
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
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}
