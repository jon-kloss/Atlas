//! `cargo run --release -p atlas-git --example blame -- <folder> (<file> | --all) [--threads N] [--each] [--names]`
//!
//! One file: lines per author (author numbers; `--names` prints the names,
//! which are personal data: keep them out of reports). `--all`: blames
//! every file at `HEAD` with the parallel driver and prints counts and the
//! time; `--each` then times every file alone on one thread and prints the
//! slowest ten.
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use atlas_core::RepoPath;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    const USAGE: &str = "usage: blame <folder> (<file> | --all) [--threads N] [--each] [--names]";
    let usage_error = |msg: &str| -> ! {
        eprintln!("{msg}\n{USAGE}");
        std::process::exit(2);
    };
    let mut positional: Vec<&String> = Vec::new();
    let (mut all, mut each, mut names) = (false, false, false);
    let mut opts = atlas_git::BlameOptions::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--all" => all = true,
            "--each" => each = true,
            "--names" => names = true,
            "--threads" => match it.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(n) if n > 0 => opts.threads = n,
                _ => usage_error("--threads needs a number of at least 1"),
            },
            f if f.starts_with("--") => usage_error(&format!("unknown flag {f}")),
            _ => positional.push(a),
        }
    }
    let (folder, file) = match (positional.as_slice(), all) {
        ([folder], true) => (*folder, None),
        ([folder, file], false) => (*folder, Some(*file)),
        _ => usage_error("give a folder and either a file or --all"),
    };
    let fail = |e: atlas_core::AtlasError| -> ! {
        eprintln!("error: {e}");
        std::process::exit(1);
    };
    let repo = match atlas_git::open(Path::new(folder)) {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("no git: no blame");
            return;
        }
        Err(e) => fail(e),
    };
    let start = Instant::now();
    let h = atlas_git::walk_history(
        &repo,
        &atlas_git::HistoryOptions::default(),
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap_or_else(|e| fail(e));
    println!(
        "history: authors={} secs={:.3}",
        h.authors.len(),
        start.elapsed().as_secs_f64()
    );
    if let Some(file) = file {
        let path = RepoPath::from_bytes(file.as_bytes().to_vec()).unwrap_or_else(|e| fail(e));
        let start = Instant::now();
        let by = atlas_git::blame_file(&repo, &path, &h.authors).unwrap_or_else(|e| fail(e));
        let total: u32 = by.iter().map(|x| x.1).sum();
        println!(
            "blame: lines={total} authors={} secs={:.3}",
            by.len(),
            start.elapsed().as_secs_f64()
        );
        for (a, n) in by {
            match h.authors.get(a as usize) {
                Some(who) if names => println!("{n:>7} {} <{}>", who.name, who.email),
                Some(_) => println!("{n:>7} author {a}"),
                None => println!("{n:>7} unknown author"),
            }
        }
        return;
    }
    let paths: Vec<RepoPath> = atlas_git::list_tree(&repo, h.head)
        .unwrap_or_else(|e| fail(e))
        .into_iter()
        .filter(|f| f.mode != atlas_git::FileMode::Submodule)
        .map(|f| f.path)
        .collect();
    let start = Instant::now();
    let res = atlas_git::blame_files(
        &repo,
        &paths,
        &h.authors,
        &opts,
        &|_| {},
        &AtomicBool::new(false),
    )
    .unwrap_or_else(|e| fail(e));
    let lines: u64 = res.files.iter().map(|f| u64::from(f.lines)).sum();
    println!(
        "blame: files={} blamed={} lines={lines} skipped={} timed_out={} failed={} threads={} secs={:.3}",
        paths.len(),
        res.files.len(),
        res.skipped.len(),
        res.timed_out.len(),
        res.failed.len(),
        opts.threads,
        start.elapsed().as_secs_f64()
    );
    for p in &res.timed_out {
        println!("timed out: {}", p.display());
    }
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
    if each {
        let mut times: Vec<(Duration, &RepoPath)> = Vec::new();
        for f in &res.files {
            let t = Instant::now();
            let _ = atlas_git::blame_file(&repo, &f.path, &h.authors);
            times.push((t.elapsed(), &f.path));
        }
        times.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (t, p) in times.iter().take(10) {
            println!("{:>8.3}s {}", t.as_secs_f64(), p.display());
        }
    }
}
