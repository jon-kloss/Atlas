//! Open a repository as the app does and print each change while files are
//! edited, branches switched or stashes popped (story #82).
//!
//! `cargo run --release -p atlas-index --example follow -- <folder> [--threads N] [--cache-dir DIR]`
//!
//! Press Enter (or close stdin) to stop.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use atlas_index::{IndexEvent, IndexSession, SessionOptions};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut folder: Option<PathBuf> = None;
    let mut opts_threads = 0usize;
    let mut cache: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--threads" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => opts_threads = n,
                None => return usage(),
            },
            "--cache-dir" => match args.next() {
                Some(d) => cache = Some(PathBuf::from(d)),
                None => return usage(),
            },
            _ if folder.is_none() && !a.starts_with('-') => folder = Some(PathBuf::from(a)),
            _ => return usage(),
        }
    }
    let Some(folder) = folder else {
        return usage();
    };
    let opts = SessionOptions {
        threads: opts_threads,
        cache_root: cache,
        ..SessionOptions::new(&folder)
    };
    let started = Instant::now();
    let events = move |e: IndexEvent| {
        let t = started.elapsed().as_secs_f64();
        match e {
            IndexEvent::Changed(c) => {
                println!(
                    "{t:>9.3} s  changed: {} added, {} removed, {} updated, {} moved, {} with new symbols, {} resized",
                    c.added.len(),
                    c.removed.len(),
                    c.updated.len(),
                    c.moved.len(),
                    c.symbols_changed.len(),
                    c.size_changed.len()
                );
                for m in c.moved.iter().take(20) {
                    println!(
                        "             moved {} -> {}",
                        m.from.display(),
                        m.to.display()
                    );
                }
                for (id, old, new) in c.size_changed.iter().take(20) {
                    println!(
                        "             {:016x}: {old} -> {new} lines",
                        id.as_i64() as u64
                    );
                }
            }
            IndexEvent::Updating { files } => println!("{t:>9.3} s  batch of {files} paths"),
            IndexEvent::OrderReady { complete } => {
                println!("{t:>9.3} s  first-commit times stored (complete: {complete})")
            }
            IndexEvent::Failed(e) => println!("{t:>9.3} s  failed: {e}"),
            IndexEvent::Finished(s) => println!(
                "{t:>9.3} s  cold index finished: {} files, {} symbols",
                s.files, s.symbols
            ),
            _ => {}
        }
    };
    let session = match IndexSession::open(&opts, Box::new(events)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("open: {e}");
            return ExitCode::FAILURE;
        }
    };
    let st = session.last_stats();
    println!(
        "open: caught up in {:.0} ms (walked {}, parsed {}, cache misses {}); watching, press Enter to stop",
        st.ms, st.files_walked, st.files_parsed, st.cache_misses
    );
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    session.shutdown();
    ExitCode::SUCCESS
}

fn usage() -> ExitCode {
    eprintln!("usage: follow <folder> [--threads N] [--cache-dir DIR]");
    ExitCode::from(2)
}
