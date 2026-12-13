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

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use atlas_graph::Store;
use atlas_index::briefing::briefing;
use atlas_index::{
    HistoryOptions, IndexOptions, LinkOptions, index_cold, index_history, index_links,
};

fn usage() -> ExitCode {
    eprintln!(
        "usage: briefing (<folder> [--threads N] [--links] [--history] | --store <index.sqlite>) [--out FILE]"
    );
    ExitCode::from(2)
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
            _tmp = tempfile::tempdir().expect("temp folder");
            let mut store = Store::create(&_tmp.path().join("index.sqlite")).expect("store");
            let cancel = AtomicBool::new(false);
            let t = Instant::now();
            let sum = index_cold(
                &IndexOptions {
                    threads,
                    refs: links,
                    ..IndexOptions::new(root)
                },
                &mut store,
                &|_| {},
                &cancel,
            )
            .expect("index");
            eprintln!(
                "cold index: {:.2}s, {} files",
                t.elapsed().as_secs_f64(),
                sum.files
            );
            if links {
                let t = Instant::now();
                let s = index_links(
                    &LinkOptions {
                        threads,
                        ..LinkOptions::new()
                    },
                    &mut store,
                    &|_| {},
                    &cancel,
                )
                .expect("links");
                eprintln!(
                    "links: {:.2}s, {} edges",
                    t.elapsed().as_secs_f64(),
                    s.edges
                );
            }
            if history {
                let t = Instant::now();
                index_history(
                    root,
                    &HistoryOptions {
                        threads: threads.max(1),
                        ..HistoryOptions::default()
                    },
                    &mut store,
                    &|_| {},
                    &cancel,
                )
                .expect("history");
                eprintln!("history: {:.2}s", t.elapsed().as_secs_f64());
            }
            store
        }
        (None, Some(p)) => match Store::open_read_only(Path::new(&p)) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("cannot open {p}: {e}");
                return ExitCode::FAILURE;
            }
        },
        _ => return usage(),
    };
    let t = Instant::now();
    let b = match briefing(&store) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("briefing failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    eprintln!(
        "briefing: {:.1} ms (load, read and compute)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    let json = b.to_json();
    match out {
        Some(p) => std::fs::write(&p, json).expect("write the output"),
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
        if msg.starts_with("failed printing to stdout") {
            std::process::exit(141);
        }
        default(info);
    }));
}
