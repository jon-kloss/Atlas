//! The `atlas` command (SDD 18.7). `atlas [path]` opens the app, `atlas index`
//! builds an index, `atlas doctor` reports. Exit codes: 0 done, 1 index
//! failed, 2 usage error, 3 another process holds the index, 4 app not
//! found, 5 golden mismatch. `atlas query` exits 1 for no index or links, 2
//! for a bad target.

mod cli;
mod doctor;
mod index;
mod open;
mod output;
mod query;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    quiet_on_closed_pipe();
    let cli = cli::Cli::parse();
    match cli.command {
        Some(cli::Command::Index(args)) => index::run(&args),
        Some(cli::Command::Doctor(args)) => doctor::run(&args),
        Some(cli::Command::Query(args)) => query::run(&args),
        None => open::run(cli.path.as_deref()),
    }
}

/// A closed stdout or stderr pipe (`| head`) ends the program quietly with 141, not a panic (#378, #389).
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
