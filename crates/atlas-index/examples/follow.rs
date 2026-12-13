//! Open a repository as the app does and print each change while files are
//! edited, branches switched or stashes popped (story #82).
//!
//! `cargo run --release -p atlas-index --example follow -- <folder> [--threads N] [--cache-dir DIR] [--links]`
//!
//! With `--links` edges are kept current (story #306): each update and each
//! step of the background pass prints the files re-resolved, the files
//! whose edges changed and the link time.
//!
//! Press Enter (or close stdin) to stop.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use atlas_index::{IndexEvent, IndexSession, LinkChange, SessionOptions};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut folder: Option<PathBuf> = None;
    let mut opts_threads = 0usize;
    let mut cache: Option<PathBuf> = None;
    let mut links = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--threads" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => opts_threads = n,
                None => return usage(),
            },
            "--links" => links = true,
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
    let started = Instant::now();
    let on_links = move |c: &LinkChange| {
        let t = started.elapsed().as_secs_f64();
        let s = &c.stats;
        let what = if s.background {
            "background step"
        } else if s.full {
            "links (full relink queued)"
        } else {
            "links"
        };
        println!(
            "{t:>9.3} s  {what}: {} re-resolved ({} referrers, {} deferred, {} waiting), \
             {} files written, {} files with changed edges, {} dead edges dropped, \
             {:.1} ms (plan {:.1}, table and resolvers {:.1}, resolve {:.1}, write {:.1}), \
             resolver state {:.1} MB",
            s.resolved.len(),
            s.referrers,
            s.deferred,
            s.pending,
            s.files_written,
            c.files.len(),
            s.killed,
            s.ms,
            s.plan_ms,
            s.prepare_ms,
            s.resolve_ms,
            s.write_ms,
            s.state_bytes as f64 / 1e6
        );
    };
    let opts = SessionOptions {
        threads: opts_threads,
        cache_root: cache,
        links,
        on_links: links.then(|| Arc::new(on_links) as atlas_index::LinkListener),
        ..SessionOptions::new(&folder)
    };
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
    eprintln!("usage: follow <folder> [--threads N] [--cache-dir DIR] [--links]");
    ExitCode::from(2)
}
