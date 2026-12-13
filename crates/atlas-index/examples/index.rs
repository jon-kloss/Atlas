//! Cold-index a folder and report each event, the summary, the index size
//! and peak memory.
//!
//! cargo run --release -p atlas-index --example index -- <folder>
//!     [--threads N] [--store FILE] [--dump FILE] [--no-cache] [--problems N] [--no-text]
//!
//! `--no-text` leaves the full-text index empty (it is filled by default,
//! as by `atlas index`); the size of its tables is printed either way.
//!
//! `--problems N` prints the share of parsed files with syntax errors and
//! the first N files with a parse problem (all if N is 0).
//!
//! Without `--store` the index goes to a temporary folder that is removed
//! afterwards. An existing `--store` file is indexed over (identity keeps
//! ids). Measurements are for reports only, never a gate number.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use atlas_graph::Store;
use atlas_index::{IndexEvent, IndexOptions, dump_graph, index_cold};

fn usage() -> ExitCode {
    eprintln!(
        "usage: index <folder> [--threads N] [--store FILE] [--dump FILE] [--no-cache] [--problems N] [--no-text]"
    );
    ExitCode::from(2)
}

fn file_size(p: &Path) -> u64 {
    let mut total = 0;
    for suffix in ["", "-wal", "-shm"] {
        let mut name = p.as_os_str().to_owned();
        name.push(suffix);
        total += std::fs::metadata(name).map_or(0, |m| m.len());
    }
    total
}

/// Peak resident memory in bytes (Linux only).
fn peak_rss() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut folder = None;
    let mut threads = 0usize;
    let mut store_path: Option<PathBuf> = None;
    let mut dump_path: Option<PathBuf> = None;
    let mut parse_cache = true;
    let mut problems: Option<usize> = None;
    let mut text = true;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--threads" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => threads = n,
                None => return usage(),
            },
            "--store" => match args.next() {
                Some(v) => store_path = Some(v.into()),
                None => return usage(),
            },
            "--no-cache" => parse_cache = false,
            "--no-text" => text = false,
            "--dump" => match args.next() {
                Some(v) => dump_path = Some(v.into()),
                None => return usage(),
            },
            "--problems" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => problems = Some(n),
                None => return usage(),
            },
            _ if folder.is_none() && !a.starts_with("--") => folder = Some(PathBuf::from(a)),
            _ => return usage(),
        }
    }
    let Some(folder) = folder else {
        return usage();
    };

    let tmp = match store_path {
        Some(_) => None,
        None => match tempfile::tempdir() {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("temporary folder: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    let db = store_path.unwrap_or_else(|| {
        tmp.as_ref()
            .map(|t| t.path().join("index.db"))
            .unwrap_or_default()
    });
    let opened = if db.exists() {
        Store::open(&db)
    } else {
        Store::create(&db)
    };
    let mut store = match opened {
        Ok(s) => s,
        Err(e) => {
            eprintln!("store: {e}");
            return ExitCode::FAILURE;
        }
    };

    let started = Instant::now();
    let opts = IndexOptions {
        threads,
        parse_cache,
        text,
        ..IndexOptions::new(&folder)
    };
    let events = |e: IndexEvent| {
        let t = started.elapsed().as_secs_f64() * 1e3;
        match e {
            IndexEvent::Finished(_) => eprintln!("{t:>9.1} ms  finished"),
            other => eprintln!("{t:>9.1} ms  {other:?}"),
        }
    };
    let cancel = AtomicBool::new(false);
    let summary = match index_cold(&opts, &mut store, &events, &cancel) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("index failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(p) = dump_path {
        let written = std::fs::File::create(&p)
            .map_err(atlas_core::AtlasError::from)
            .and_then(|f| {
                let mut w = std::io::BufWriter::new(f);
                dump_graph(&store, &mut w)?;
                std::io::Write::flush(&mut w).map_err(atlas_core::AtlasError::from)
            });
        if let Err(e) = written {
            eprintln!("dump: {e}");
            return ExitCode::FAILURE;
        }
    }
    if let Some(n) = problems {
        match store.parse_problems() {
            Ok(rows) => {
                let parsed = summary.files_parsed.max(1) as f64;
                println!(
                    "syntax errors: {} of {} parsed files ({:.1}%)",
                    summary.files_with_errors,
                    summary.files_parsed,
                    summary.files_with_errors as f64 / parsed * 100.0
                );
                let take = if n == 0 { rows.len() } else { n };
                for r in rows.iter().take(take) {
                    let line = r.line.map_or(String::new(), |l| format!(":{l}"));
                    println!(
                        "problem {:?} {}{line} ({} error nodes)",
                        r.problem,
                        r.path.display(),
                        r.count
                    );
                }
            }
            Err(e) => eprintln!("problems: {e}"),
        }
    }
    let counts = store.counts().ok();
    let cache = (store.cache_entries().ok(), store.cache_bytes().ok());
    let text_bytes: Option<u64> = store.table_bytes().ok().map(|t| {
        t.iter()
            .filter(|(n, _)| n.starts_with("text_"))
            .map(|(_, b)| b)
            .sum()
    });
    drop(store);
    let size = file_size(&db);
    println!("{summary:#?}");
    if let Some(c) = counts {
        println!("store rows: {c:?}");
    }
    let share = if summary.source_bytes > 0 {
        size as f64 / summary.source_bytes as f64 * 100.0
    } else {
        0.0
    };
    if let (Some(n), Some(b)) = cache {
        println!("parse cache: {n} entries, {b} bytes");
    }
    println!(
        "index size: {size} bytes, {share:.1}% of {} source bytes",
        summary.source_bytes
    );
    if let Some(b) = text_bytes {
        let share = b as f64 / summary.source_bytes.max(1) as f64 * 100.0;
        println!("text index: {b} bytes, {share:.2}% of source (text_index and text_row tables)");
    }
    match peak_rss() {
        Some(b) => println!("peak memory: {:.1} MiB", b as f64 / (1024.0 * 1024.0)),
        None => println!("peak memory: not measured on this OS"),
    }
    ExitCode::SUCCESS
}
