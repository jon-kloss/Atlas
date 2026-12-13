//! `cargo run --release -p atlas-git --example history -- <folder> [--threads N] [--max-files N] [--count N]`
//!
//! Walks the history like the history lenses will and prints counts only:
//! commits, merges, file changes, lines, authors, oldest commit, whether the
//! history is complete, time, peak memory (Linux) and the files with the most
//! commits. No author names are printed.
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    const USAGE: &str = "usage: history <folder> [--threads N] [--max-files N] [--count N]";
    let usage_error = |msg: &str| -> ! {
        eprintln!("{msg}\n{USAGE}");
        std::process::exit(2);
    };
    let mut folder: Option<&String> = None;
    let mut opts = atlas_git::HistoryOptions::default();
    let mut count = 10;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--threads" | "--max-files" | "--count" => {
                let Some(n) = it.next().and_then(|v| v.parse::<usize>().ok()) else {
                    usage_error(&format!("{a} needs a number"));
                };
                match a.as_str() {
                    "--threads" if n == 0 => usage_error("--threads must be at least 1"),
                    "--threads" => opts.threads = n,
                    "--max-files" => opts.max_files_per_commit = n,
                    _ => count = n,
                }
            }
            f if f.starts_with("--") => usage_error(&format!("unknown flag {f}")),
            _ if folder.is_none() => folder = Some(a),
            _ => usage_error(&format!("unexpected argument {a}")),
        }
    }
    let Some(folder) = folder else {
        usage_error("missing folder");
    };
    let repo = match atlas_git::open(Path::new(folder)) {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("no git: no history");
            return;
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let start = Instant::now();
    let h = match atlas_git::walk_history(&repo, &opts, &|_| {}, &AtomicBool::new(false)) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let secs = start.elapsed().as_secs_f64();
    let changes: usize = h.commits.iter().map(|c| c.files.len()).sum();
    let (added, removed) = h
        .commits
        .iter()
        .flat_map(|c| &c.files)
        .fold((0u64, 0u64), |s, f| {
            (s.0 + u64::from(f.added), s.1 + u64::from(f.removed))
        });
    let uncounted = h.commits.iter().filter(|c| !c.lines_counted).count();
    println!(
        "history: commits={} merges={} file_changes={} added={} removed={} authors={} \
         oldest_time={} complete={} mailmap={} commits_without_line_counts={} blobs_skipped={} \
         threads={} secs={secs:.3}",
        h.commits.len(),
        h.merges,
        changes,
        added,
        removed,
        h.authors.len(),
        h.oldest_time,
        h.complete,
        h.mailmap,
        uncounted,
        h.blobs_skipped,
        opts.threads,
    );
    print_peak();
    let mut per_file: HashMap<&atlas_core::RepoPath, u32> = HashMap::new();
    for f in h
        .commits
        .iter()
        .flat_map(|c| &c.files)
        .filter(|f| f.at_head)
    {
        *per_file.entry(&f.path).or_insert(0) += 1;
    }
    let mut top: Vec<_> = per_file.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (p, n) in top.into_iter().take(count) {
        println!("{n:>6} {}", p.display());
    }
}

fn print_peak() {
    if let Some(line) = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .map(str::to_string)
        })
    {
        println!(
            "peak resident: {}",
            line.trim_start_matches("VmHWM:").trim()
        );
    }
}
