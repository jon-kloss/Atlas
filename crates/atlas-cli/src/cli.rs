//! Argument types (SDD 18.7). Only commands that work are registered.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser, Debug)]
#[command(name = "atlas", version, about = "Atlas: a city map of your code")]
#[command(args_conflicts_with_subcommands = true)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    /// Open the app on this folder (default: the current folder). A folder
    /// named like a subcommand is written `./index`.
    pub path: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Build or refresh a repository's index without opening a window
    Index(IndexArgs),
    /// Report what Atlas can see on this machine
    Doctor(DoctorArgs),
    /// Ask an indexed repository: blast radius, paths, cycles, unused code
    Query(crate::query::QueryArgs),
}

#[derive(clap::Args, Debug)]
pub struct DoctorArgs {
    /// The repository whose index to report on (default: the current folder)
    pub path: Option<PathBuf>,
    /// Print one JSON object instead of text
    #[arg(long)]
    pub json: bool,
    /// Cache folder root instead of the OS cache folder
    #[arg(long, value_name = "DIR", env = "ATLAS_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,
}

#[derive(clap::Args, Debug)]
pub struct IndexArgs {
    /// The repository folder (default: the current folder)
    pub path: Option<PathBuf>,
    /// Parse workers, at least 1 (default: the core count minus one)
    #[arg(long, value_parser = at_least_one::<usize>)]
    pub threads: Option<usize>,
    /// Build a new index from scratch and swap it in
    #[arg(long)]
    pub rebuild: bool,
    /// Print the summary as one JSON object on stdout and nothing else
    #[arg(long)]
    pub json: bool,
    /// List files with parse problems
    #[arg(long)]
    pub problems: bool,
    /// Also resolve references into edges (the resolve stage); the dump and
    /// golden snapshots then cover edges and their sites. Without it, the
    /// edges of an earlier `--links` run are removed
    #[arg(long)]
    pub links: bool,
    /// Read this SCIP index file and store its definitions and references
    /// as Exact edges for the files it covers. Atlas only reads the file; it
    /// never runs an indexer
    #[arg(long, value_name = "FILE", requires = "links")]
    pub scip: Option<PathBuf>,
    /// Write the deterministic text dump of the graph to this file
    #[arg(long, value_name = "FILE")]
    pub dump: Option<PathBuf>,
    /// Compare the index with the committed golden snapshot NAME; exit 5 on a
    /// mismatch (SDD 23.3)
    #[arg(long, value_name = "NAME", conflicts_with = "write_golden")]
    pub check_golden: Option<String>,
    /// Write the golden snapshot NAME from this index; read the sample first
    #[arg(long, value_name = "NAME")]
    pub write_golden: Option<String>,
    /// Folder of golden snapshots
    #[arg(long, value_name = "DIR", default_value = "testdata/golden")]
    pub golden_dir: PathBuf,
    /// Cache folder root instead of the OS cache folder
    #[arg(long, value_name = "DIR", env = "ATLAS_CACHE_DIR")]
    pub cache_dir: Option<PathBuf>,
    /// Also read the git history into the index: commits per file, authors,
    /// per-file counts and files that change together
    #[arg(long)]
    pub history: bool,
    /// With --history, also blame every source file (slower)
    #[arg(long, requires = "history")]
    pub blame: bool,
    /// Print nothing on success (errors still go to stderr; `--json` and golden results still print)
    #[arg(long, short)]
    pub quiet: bool,
}

/// A count that must be 1 or more (`0` is a usage error, not "all cores").
pub fn at_least_one<T: std::str::FromStr + PartialEq + Default>(s: &str) -> Result<T, String> {
    let n: T = s
        .parse()
        .map_err(|_| format!("`{s}` is not a whole number"))?;
    if n == T::default() {
        Err("must be at least 1".to_string())
    } else {
        Ok(n)
    }
}
