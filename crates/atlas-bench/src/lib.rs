//! Benchmark harness and the one report format for every M0 measurement.
//!
//! Every suite produces a [`Report`]. [`Report::write`] stores it as
//! `<host_label>-<suite>.json`, so numbers from different machines can be
//! compared and the gate report assembled without hand copying (decision 0015).
//!
//! # Adding a suite
//!
//! One new file and one registration line:
//!
//! 1. Create `src/suites/my_suite.rs` implementing [`Suite`]:
//!
//! ```
//! use atlas_bench::{Context, Report, Suite};
//!
//! pub struct MySuite;
//!
//! impl Suite for MySuite {
//!     fn name(&self) -> &'static str {
//!         "my-suite"
//!     }
//!     fn run(&self, ctx: &Context) -> anyhow::Result<Report> {
//!         let mut report = ctx.new_report(self.name());
//!         // report.measurements.push(...);
//!         Ok(report)
//!     }
//! }
//! ```
//!
//! 2. Add `pub mod my_suite;` to `src/suites/mod.rs` and one line,
//!    `&my_suite::MySuite,`, to the list returned by `suites::all()`.
//!
//! Reports never contain a hostname, user name or path under the home folder.

pub mod findability;
pub mod gate;
#[cfg(test)]
mod gpu_lock;
pub mod quality;
pub mod report;
pub mod stats;
pub mod suites;
pub mod teaching;

pub use atlas_render::viewer::MAX_BUILDINGS;
pub use report::{
    Budget, CapsInfo, Comparison, GpuInfo, HostInfo, Measurement, RenderInfo, Report,
    SCHEMA_VERSION, Verdict, ensure_writable_dir, validate_host_label, verdict_with_error,
};

/// The most frames per pass any bench flag accepts (#46).
pub const MAX_FRAMES: u32 = 10_000_000;

/// Checks a `--buildings` value against `1..=MAX_BUILDINGS`.
pub fn check_buildings(n: u32) -> Result<u32, String> {
    if (1..=MAX_BUILDINGS).contains(&n) {
        Ok(n)
    } else {
        Err(format!("--buildings must be 1 to {MAX_BUILDINGS}, got {n}"))
    }
}

/// Checks a `--frames` value against `1..=MAX_FRAMES`.
pub fn check_frames(n: u32) -> Result<u32, String> {
    if (1..=MAX_FRAMES).contains(&n) {
        Ok(n)
    } else {
        Err(format!("--frames must be 1 to {MAX_FRAMES}, got {n}"))
    }
}
pub use stats::Stats;

/// Decimal, or hexadecimal with a `0x` prefix.
pub fn parse_seed(s: &str) -> Result<u64, String> {
    let t = s.replace('_', "");
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => t.parse(),
    }
    .map_err(|_| format!("invalid seed {s:?}: use a decimal or 0x hex number"))
}

/// `docs/reports/m0` under the workspace root containing `start`, if there is one.
pub fn default_out(start: &std::path::Path) -> std::path::PathBuf {
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if manifest.is_file()
            && dir.join("crates").is_dir()
            && std::fs::read_to_string(&manifest).is_ok_and(|t| t.contains("[workspace]"))
        {
            return dir.join("docs/reports/m0");
        }
    }
    std::path::PathBuf::from(".")
}

/// Per-run options a suite may read. Suites ignore what they do not use.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Repository folder to measure (`index`).
    pub repo: Option<std::path::PathBuf>,
    /// Worker threads; 0 means the suite's default (`index`).
    pub threads: usize,
    /// The caller declares the file cache was cold for this run (`index`).
    pub cold: bool,
    /// Name added to the report file, `<label>-<suite>-<run-id>.json` (`index`).
    pub run_id: Option<String>,
    /// Folder the report goes to, for suites that write sidecar files
    /// (`frame`). Set by the binary.
    pub out_dir: Option<std::path::PathBuf>,
    /// Synthetic city size (`frame`). Default 1,000,000.
    pub buildings: Option<u32>,
    /// Synthetic city seed (`frame`). Default: the generator's default seed.
    pub seed: Option<u64>,
    /// Surface size in physical pixels (`frame`). Default 2560 by 1440.
    pub size: Option<(u32, u32)>,
    /// Window, offscreen or both (`frame`). Default both.
    pub mode: Option<suites::frame::FrameMode>,
    /// Frames per pass over the path (`frame`). Default 3,600.
    pub frames: Option<u32>,
    /// Worker threads of run A and run B (`layout-determinism`). Default: 1
    /// and the default thread count, at least 2.
    pub threads_a: Option<usize>,
    pub threads_b: Option<usize>,
    /// Commits replayed (`layout-replay`). Default 500.
    pub commits: Option<usize>,
    /// Window in commits (`layout-replay`). Default 100.
    pub window: Option<usize>,
    /// Render quality asked for (`frame`). Default: the renderer's.
    pub quality: Option<atlas_render::RenderQuality>,
    /// Feature switches (`frame`). Default: everything M1 added.
    pub features: Option<suites::frame::features::FeatureSet>,
    /// Also run each feature off, offscreen (`frame`).
    pub ablate: bool,
    /// Synthetic graph size in files (`blast-radius`). Default 100,000.
    pub files: Option<u32>,
    /// Dependency depth (`blast-radius`). Default 3.
    pub depth: Option<u32>,
    /// Queries per group (`blast-radius`). Default 1,000.
    pub queries: Option<usize>,
    /// A graph store written by the indexer, instead of the synthetic graph
    /// (`blast-radius`, `accuracy`).
    pub store: Option<std::path::PathBuf>,
    /// SCIP index file of the repository (`accuracy`).
    pub scip: Option<std::path::PathBuf>,
    /// Only this language: rust, python or typescript (`accuracy`).
    pub lang: Option<String>,
    /// Write the first N false positives and false negatives per language
    /// and kind beside the report (`accuracy`).
    pub misses: Option<usize>,
    /// Largest SCIP index read, in bytes (`accuracy`). Default 2 GiB.
    pub scip_max_bytes: Option<u64>,
}

/// Inputs every suite receives.
#[derive(Debug, Clone)]
pub struct Context {
    /// Validated host label (decision 0015).
    pub host_label: String,
    /// Commit the harness was built from, or `"unknown"`.
    pub atlas_commit: String,
    pub options: Options,
}

impl Context {
    /// Builds a context, validating the label.
    pub fn new(host_label: &str) -> anyhow::Result<Self> {
        validate_host_label(host_label)?;
        Ok(Self {
            host_label: host_label.to_string(),
            atlas_commit: env!("ATLAS_COMMIT").to_string(),
            options: Options::default(),
        })
    }

    /// A report pre-filled with commit, label, start time and host facts.
    pub fn new_report(&self, suite: &str) -> Report {
        Report::new(suite, &self.host_label, &self.atlas_commit)
    }
}

/// A benchmark suite. Later stories add one implementation each.
pub trait Suite {
    /// Name used on the command line and in the report file name.
    fn name(&self) -> &'static str;
    /// Runs the suite and returns its report.
    fn run(&self, ctx: &Context) -> anyhow::Result<Report>;
    /// Extra part of the report file name, `<label>-<suite>-<variant>.json`.
    fn file_variant(&self, _ctx: &Context) -> Option<String> {
        None
    }
    /// True when the finished report means the process must exit non-zero
    /// (a correctness check, not a timing: decision 0011 keeps timings out).
    fn failed(&self, _report: &Report) -> bool {
        false
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn counts_are_capped() {
        assert_eq!(check_buildings(1), Ok(1));
        assert_eq!(check_buildings(MAX_BUILDINGS), Ok(MAX_BUILDINGS));
        for bad in [0, MAX_BUILDINGS + 1, u32::MAX] {
            assert!(check_buildings(bad).unwrap_err().contains("1 to 100000000"));
        }
        assert_eq!(check_frames(MAX_FRAMES), Ok(MAX_FRAMES));
        for bad in [0, MAX_FRAMES + 1, u32::MAX] {
            assert!(check_frames(bad).unwrap_err().contains("1 to 10000000"));
        }
    }
}
