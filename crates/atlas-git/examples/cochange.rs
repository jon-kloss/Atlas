//! `cargo run --release -p atlas-git --example cochange -- <folder> [--threads N] [--count N]`
//!
//! Walks the history, then finds the files at `HEAD` that change together
//! (SDD 6.1). Prints the pair count, both times, peak memory (Linux) and the
//! pairs with the most shared commits.
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    const USAGE: &str = "usage: cochange <folder> [--threads N] [--count N]";
    let usage_error = |msg: &str| -> ! {
        eprintln!("{msg}\n{USAGE}");
        std::process::exit(2);
    };
    let mut folder: Option<&String> = None;
    let mut opts = atlas_git::HistoryOptions::default();
    let mut count = 20;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--threads" | "--count" => {
                let Some(n) = it.next().and_then(|v| v.parse::<usize>().ok()) else {
                    usage_error(&format!("{a} needs a number"));
                };
                match a.as_str() {
                    "--threads" if n == 0 => usage_error("--threads must be at least 1"),
                    "--threads" => opts.threads = n,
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
    let fail = |e: atlas_core::AtlasError| -> ! {
        eprintln!("error: {e}");
        std::process::exit(1);
    };
    let repo = match atlas_git::open(Path::new(folder)) {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("no git: no pairs");
            return;
        }
        Err(e) => fail(e),
    };
    let start = Instant::now();
    let h = atlas_git::walk_history(&repo, &opts, &|_| {}, &AtomicBool::new(false))
        .unwrap_or_else(|e| fail(e));
    let walk_secs = start.elapsed().as_secs_f64();
    let live: Vec<atlas_core::RepoPath> = atlas_git::list_tree(&repo, h.head)
        .unwrap_or_else(|e| fail(e))
        .into_iter()
        .filter(|f| f.mode != atlas_git::FileMode::Submodule)
        .map(|f| f.path)
        .collect();
    let start = Instant::now();
    let mut pairs = atlas_git::cochange(&h, &live);
    let pair_secs = start.elapsed().as_secs_f64();
    println!(
        "cochange: commits={} live_files={} pairs={} walk_secs={walk_secs:.3} pair_secs={pair_secs:.3}",
        h.commits.len(),
        live.len(),
        pairs.len()
    );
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
    pairs.sort_by(|a, b| {
        b.shared
            .cmp(&a.shared)
            .then_with(|| a.a.cmp(&b.a))
            .then_with(|| a.b.cmp(&b.b))
    });
    for p in pairs.iter().take(count) {
        println!(
            "{:>5} {:>4.0}% {}  {}",
            p.shared,
            p.share_of_lesser * 100.0,
            p.a.display(),
            p.b.display()
        );
    }
}
