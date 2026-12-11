//! `atlas-bench <suite> --host-label <label> [--out <dir>]`
//!
//! Exit code: 0 whenever the suite ran and the report was written, even if a
//! measurement failed its budget (CI must not gate on timing, decision 0011).
//! Read the `PASS`/`FAIL` lines or the `verdict` fields before committing a report.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Result, bail};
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
