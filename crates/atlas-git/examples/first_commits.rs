//! `cargo run --release -p atlas-git --example first_commits -- <folder> [--threads N] [--count N]`
//!
//! Prints the walk totals and the oldest and newest files by first-commit
//! time (seconds since the epoch, author time).
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    const USAGE: &str = "usage: first_commits <folder> [--threads N] [--count N]";
    let usage_error = |msg: &str| -> ! {
        eprintln!("{msg}\n{USAGE}");
        std::process::exit(2);
    };
    let mut folder: Option<&String> = None;
    let mut threads_arg: Option<usize> = None;
    let mut count_arg: Option<usize> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--threads" | "--count" => {
                let Some(n) = it.next().and_then(|v| v.parse::<usize>().ok()) else {
                    usage_error(&format!("{a} needs a number"));
                };
                if a == "--threads" {
                    if n == 0 {
                        usage_error("--threads must be at least 1");
                    }
                    threads_arg = Some(n);
                } else {
                    count_arg = Some(n);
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
    let threads =
        threads_arg.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let count = count_arg.unwrap_or(10);
    let repo = match atlas_git::open(Path::new(folder)) {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("no git: layout order falls back to path");
            return;
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let start = Instant::now();
    let result =
        atlas_git::first_commit_times_threads(&repo, threads, &|_| {}, &AtomicBool::new(false));
    let secs = start.elapsed().as_secs_f64();
    let fc = match result {
        Ok(fc) => fc,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let missing = fc
        .times
        .iter()
        .filter(|(_, t)| *t == atlas_git::NO_COMMIT_TIME)
        .count();
    println!(
        "files {}  commits walked {}  complete {}  without a time {}  threads {}  seconds {:.2}",
        fc.times.len(),
        fc.commits_walked,
        fc.complete,
        missing,
        atlas_git::clamp_threads(threads),
        secs
    );
    let mut sorted: Vec<_> = fc
        .times
        .iter()
        .filter(|(_, t)| *t != atlas_git::NO_COMMIT_TIME)
        .collect();
    sorted.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    let oldest = count.min(sorted.len());
    let newest = count.min(sorted.len() - oldest);
    let mut out = String::from("oldest:\n");
    for (p, t) in &sorted[..oldest] {
        out.push_str(&format!("  {t}  {}\n", p.display()));
    }
    out.push_str("newest:\n");
    for (p, t) in &sorted[sorted.len() - newest..] {
        out.push_str(&format!("  {t}  {}\n", p.display()));
    }
    // Ignore a closed pipe (`| head`).
    let _ = std::io::Write::write_all(&mut std::io::stdout(), out.as_bytes());
}
