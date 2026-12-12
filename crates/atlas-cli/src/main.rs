//! The `atlas` command (SDD 18.7). Exit codes: 0 done, 1 index failed,
//! 2 usage error, 3 another process holds the index.

mod cli;
mod index;
mod output;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    let cli = cli::Cli::parse();
    match cli.command {
        cli::Command::Index(args) => index::run(&args),
    }
}
