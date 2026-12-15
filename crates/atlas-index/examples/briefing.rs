//! Print the briefing and first-tour data of a folder or a stored index as
//! JSON (story #366).
//!
//! cargo run --release -p atlas-index --example briefing -- <folder>
//!     [--threads N] [--links] [--history] [--out FILE]
//! cargo run --release -p atlas-index --example briefing -- --store <index.sqlite>
//!
//! With a folder, it is cold-indexed into a temporary store first; `--links`
//! runs the resolve stage and `--history` stores git history (no blame).
//! The JSON goes to stdout or `--out`; timings go to stderr. Author names
//! and emails are never read by the briefing.
//!
//! Exit 0 done, 1 failed (indexing or writing the output), 2 bad input: a
//! usage error, a folder that is missing or not a folder, or a `--store`
//! that is missing or not an Atlas index (#579). Each error is one line.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use atlas_core::AtlasError;
use atlas_graph::Store;
use atlas_index::briefing::{briefing, check_folder, open_store};
use atlas_index::{
    HistoryOptions, IndexOptions, LinkOptions, index_cold, index_history, index_links,
};

fn usage() -> ExitCode {
    eprintln!(
        "usage: briefing (<folder> [--threads N] [--links] [--history] | --store <index.sqlite>) [--out FILE]"
    );
    ExitCode::from(2)
}

/// One line on stderr and the exit code.
fn fail(code: u8, message: impl std::fmt::Display) -> ExitCode {
    eprintln!("briefing: {message}");
    ExitCode::from(code)
}

/// Bad input (an `Invalid` error) exits 2 with the reason alone; any
/// other error is a failure, exit 1.
fn bad_input(e: AtlasError) -> ExitCode {
    match e {
        AtlasError::Invalid(m) => fail(2, m),
        e => fail(1, e),
    }
}

fn main() -> ExitCode {
    quiet_on_closed_pipe();
    let mut args = std::env::args().skip(1);
    let mut folder = None;
    let mut store_path = None;
    let mut out = None;
    let mut threads = 0usize;
    let mut links = false;
    let mut history = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--threads" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => threads = n,
                None => return usage(),
            },
            "--links" => links = true,
            "--history" => history = true,
            "--store" => match args.next() {
                Some(p) => store_path = Some(p),
                None => return usage(),
            },
            "--out" => match args.next() {
                Some(p) => out = Some(p),
                None => return usage(),
            },
            s if !s.starts_with("--") && folder.is_none() => folder = Some(s.to_string()),
            _ => return usage(),
        }
    }
    let _tmp;
    let store = match (folder, store_path) {
        (Some(folder), None) => {
            let root = Path::new(&folder);
            if let Err(e) = check_folder(root) {
                return bad_input(e);
            }
            _tmp = match tempfile::tempdir() {
                Ok(t) => t,
                Err(e) => return fail(1, format!("temp folder: {e}")),
            };
            let mut store = match Store::create(&_tmp.path().join("index.sqlite")) {
                Ok(s) => s,
                Err(e) => return fail(1, e),
            };
            let cancel = AtomicBool::new(false);
            let t = Instant::now();
            let sum = match index_cold(
                &IndexOptions {
                    threads,
                    refs: links,
                    ..IndexOptions::new(root)
                },
                &mut store,
                &|_| {},
                &cancel,
            ) {
                Ok(s) => s,
                Err(e) => return fail(1, format!("index failed: {e}")),
            };
            eprintln!(
                "cold index: {:.2}s, {} files",
                t.elapsed().as_secs_f64(),
                sum.files
            );
            if links {
                let t = Instant::now();
                let s = match index_links(
                    &LinkOptions {
                        threads,
                        ..LinkOptions::new()
                    },
                    &mut store,
                    &|_| {},
                    &cancel,
                ) {
                    Ok(s) => s,
                    Err(e) => return fail(1, format!("links failed: {e}")),
                };
                eprintln!(
                    "links: {:.2}s, {} edges",
                    t.elapsed().as_secs_f64(),
                    s.edges
                );
            }
            if history {
                let t = Instant::now();
                if let Err(e) = index_history(
                    root,
                    &HistoryOptions {
                        threads: threads.max(1),
                        ..HistoryOptions::default()
                    },
                    &mut store,
                    &|_| {},
                    &cancel,
                ) {
                    return fail(1, format!("history failed: {e}"));
                }
                eprintln!("history: {:.2}s", t.elapsed().as_secs_f64());
            }
            store
        }
        (None, Some(p)) => match open_store(Path::new(&p)) {
            Ok(s) => s,
            Err(e) => return bad_input(e),
        },
        _ => return usage(),
    };
    let t = Instant::now();
    let b = match briefing(&store) {
        Ok(b) => b,
        Err(e) => return fail(1, format!("briefing failed: {e}")),
    };
    eprintln!(
        "briefing: {:.1} ms (load, read and compute)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    let json = b.to_json();
    match out {
        Some(p) => {
            if let Err(e) = std::fs::write(&p, json) {
                return fail(1, format!("{p}: {e}"));
            }
        }
        None => print!("{json}"),
    }
    ExitCode::SUCCESS
}

/// A closed output pipe (`| head`) ends the program quietly with 141, not a panic (#378).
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
