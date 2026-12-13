//! Cold-index a folder and report each event, the summary, the index size
//! and peak memory.
//!
//! cargo run --release -p atlas-index --example index -- <folder>
//!     [--threads N] [--store FILE] [--dump FILE] [--no-cache] [--problems N]
//!     [--links] [--no-text]
//!
//! `--no-text` leaves the full-text index empty (it is filled by default,
//! as by `atlas index`); the size of its tables is printed either way.
//!
//! `--links` extracts references during the parse and then runs the resolve
//! stage (`index_links`): it prints its summary and statistics, rows and
//! bytes per link table, index size with and without them, and the peak
//! memory of the resolve stage alone (Linux: the peak is reset before it).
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
use atlas_index::{
    IndexEvent, IndexOptions, LinkEvent, LinkOptions, dump_graph, index_cold, index_links,
};

fn usage() -> ExitCode {
    eprintln!(
        "usage: index <folder> [--threads N] [--store FILE] [--dump FILE] [--no-cache] [--problems N] [--links] [--no-text]"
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
    quiet_on_closed_pipe();
    let mut args = std::env::args().skip(1);
    let mut folder = None;
    let mut threads = 0usize;
    let mut store_path: Option<PathBuf> = None;
    let mut dump_path: Option<PathBuf> = None;
    let mut parse_cache = true;
    let mut problems: Option<usize> = None;
    let mut text = true;
    let mut links = false;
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
            "--links" => links = true,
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
        refs: links,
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
    let link_summary = if links {
        let cold_peak = peak_rss();
        // Linux: writing 5 resets the peak resident size (VmHWM).
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        let lopts = LinkOptions {
            threads,
            parse_cache,
            ..LinkOptions::new()
        };
        let events = |e: LinkEvent| {
            let t = started.elapsed().as_secs_f64() * 1e3;
            match e {
                LinkEvent::Finished(_) => eprintln!("{t:>9.1} ms  links finished"),
                other => eprintln!("{t:>9.1} ms  {other:?}"),
            }
        };
        match index_links(&lopts, &mut store, &events, &cancel) {
            Ok(l) => Some((l, cold_peak, peak_rss())),
            Err(e) => {
                eprintln!("links failed: {e}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let table_bytes = store.table_bytes().unwrap_or_default();
    let link_rows: Vec<(&str, Option<i64>)> = ["edge", "edge_site", "ref_name"]
        .iter()
        .map(|t| {
            let n = store
                .raw_connection()
                .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
                .ok();
            (*t, n)
        })
        .collect();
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
        println!("text index: {b} bytes, {share:.2}% of source (text_index tables)");
    }
    // The parse cache's pages on disk, apart (story #385: shown separately).
    if let Some(b) = table_bytes
        .iter()
        .find(|(n, _)| n == "parse_cache")
        .map(|(_, b)| *b)
    {
        let src = summary.source_bytes.max(1) as f64;
        println!(
            "parse cache on disk: {b} bytes, {:.1}% of source; index without it: {} bytes, {:.1}% of source",
            b as f64 / src * 100.0,
            size.saturating_sub(b),
            size.saturating_sub(b) as f64 / src * 100.0
        );
    }
    let mib = |b: u64| b as f64 / (1024.0 * 1024.0);
    let Some((l, cold_peak, links_peak)) = link_summary else {
        match peak_rss() {
            Some(b) => println!("peak memory: {:.1} MiB", mib(b)),
            None => println!("peak memory: not measured on this OS"),
        }
        return ExitCode::SUCCESS;
    };
    print!("{}", l.stats);
    println!(
        "links: files={} resolved_files={} stale={} written={} deleted={} references={} imports={} \
         edges={} sites={} ref_names={} cache_hits={} cache_misses={}",
        l.files,
        l.files_resolved,
        l.stale,
        l.files_written,
        l.deleted_files,
        l.references,
        l.imports,
        l.edges,
        l.sites,
        l.ref_names,
        l.cache_hits,
        l.cache_misses
    );
    let pct = |n: u64| {
        if l.references == 0 {
            0.0
        } else {
            n as f64 / l.references as f64 * 100.0
        }
    };
    let c = l.by_confidence;
    println!(
        "links references: exact {:.1}% resolved {:.1}% likely {:.1}% possible {:.1}% unresolved {:.1}% other {:.1}%",
        pct(c[3]),
        pct(c[2]),
        pct(c[1]),
        pct(c[0]),
        pct(l.unresolved),
        pct(l.references - c.iter().sum::<u64>() - l.unresolved)
    );
    println!(
        "links seconds: read {:.2}, resolve {:.2}, write {:.2}, total {:.2}",
        l.read_ms / 1e3,
        l.resolve_ms / 1e3,
        l.write_ms / 1e3,
        l.total_ms / 1e3
    );
    for (t, n) in &link_rows {
        println!("rows {t}: {}", n.map_or("?".into(), |n| n.to_string()));
    }
    let mut link_bytes = 0u64;
    for (name, b) in &table_bytes {
        if ["edge", "edge_dst", "edge_site", "ref_name", "ref_name_file"].contains(&name.as_str()) {
            println!("bytes {name}: {b}");
            link_bytes += b;
        }
    }
    let used: u64 = table_bytes.iter().map(|(_, b)| b).sum();
    let src = summary.source_bytes.max(1) as f64;
    println!(
        "index used bytes: {used} ({:.1}% of source), without link tables {} ({:.1}%)",
        used as f64 / src * 100.0,
        used - link_bytes.min(used),
        (used - link_bytes.min(used)) as f64 / src * 100.0
    );
    match (cold_peak, links_peak) {
        (Some(a), Some(b)) => println!(
            "peak memory: cold index {:.1} MiB, resolve stage {:.1} MiB",
            mib(a),
            mib(b)
        ),
        _ => println!("peak memory: not measured on this OS"),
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
