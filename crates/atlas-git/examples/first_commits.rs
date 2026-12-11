//! `cargo run --release -p atlas-git --example first_commits -- <folder> [--threads N] [--count N]`
//!
//! Prints the walk totals and the oldest and newest files by first-commit
//! time (seconds since the epoch, author time).
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(folder) = args.first().filter(|a| !a.starts_with("--")) else {
        eprintln!("usage: first_commits <folder> [--threads N] [--count N]");
        std::process::exit(2);
    };
    let flag = |name: &str| -> Option<usize> {
        let i = args.iter().position(|a| a == name)?;
        match args.get(i + 1).and_then(|v| v.parse().ok()) {
            Some(n) => Some(n),
            None => {
                eprintln!("{name} needs a number");
                std::process::exit(2);
            }
        }
    };
    let threads = flag("--threads")
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()));
    let count = flag("--count").unwrap_or(10);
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
        threads,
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
