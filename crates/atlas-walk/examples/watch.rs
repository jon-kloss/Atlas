//! `cargo run -p atlas-walk --example watch -- <folder> [--poll] [--measure N]`
//!
//! Prints each batch as it arrives. With `--measure N`, writes N files into
//! the folder one at a time (and removes them), and prints the latency from
//! write to batch: median, 95th percentile and maximum.
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use atlas_walk::{WalkOptions, WalkRules, WatchMode, Watcher, load_config};

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(root) = args.first().filter(|a| !a.starts_with("--")) else {
        eprintln!("usage: watch <folder> [--poll] [--measure N]");
        return std::process::ExitCode::from(2);
    };
    let poll = args.iter().any(|a| a == "--poll");
    let measure: Option<usize> = match args.iter().position(|a| a == "--measure") {
        None => None,
        Some(i) => match args.get(i + 1).and_then(|n| n.parse().ok()) {
            Some(n) => Some(n),
            None => {
                eprintln!("--measure needs a number");
                return std::process::ExitCode::from(2);
            }
        },
    };
    let root = std::path::PathBuf::from(root);
    if !root.is_dir() {
        eprintln!("not a folder: {}", root.display());
        return std::process::ExitCode::from(2);
    }
    let opts = WalkOptions::new(&root);
    let (config, _) = load_config(&root);
    let (rules, _) = WalkRules::new(&root, &opts.skip_dirs, &config);
    let mode = if poll {
        WatchMode::Poll(Duration::from_secs(2))
    } else {
        WatchMode::Native
    };
    let (tx, rx) = mpsc::channel();
    let watcher = match Watcher::start(&root, Arc::new(rules), mode, move |b| {
        let _ = tx.send((Instant::now(), b));
    }) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("cannot watch: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    if let Some(n) = measure {
        std::thread::sleep(Duration::from_millis(500));
        let mut lat = Vec::new();
        for i in 0..n {
            let p = root.join(format!(".atlas-watch-probe-{i}"));
            let t0 = Instant::now();
            std::fs::write(&p, "x").unwrap();
            if let Ok((at, _)) = rx.recv_timeout(Duration::from_secs(5)) {
                lat.push(at.duration_since(t0));
            }
            let _ = std::fs::remove_file(&p);
            // Drain the removal batch.
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        if lat.is_empty() {
            eprintln!("saves 0/{n}: no batch arrived");
            return std::process::ExitCode::FAILURE;
        }
        lat.sort();
        let at = |q: f64| lat[((lat.len() as f64 * q) as usize).min(lat.len() - 1)];
        println!(
            "saves {}/{n}  median {:?}  p95 {:?}  max {:?}",
            lat.len(),
            at(0.5),
            at(0.95),
            lat[lat.len() - 1]
        );
        watcher.stop();
        return std::process::ExitCode::SUCCESS;
    }
    println!("watching {} (Ctrl-C to stop)", root.display());
    while let Ok((_, b)) = rx.recv() {
        println!("--- batch");
        for p in &b.changed {
            println!("  changed {}", p.display());
        }
        for p in &b.removed {
            println!("  removed {}", p.display());
        }
        for p in &b.rescan {
            println!("  rescan  /{}", p.display());
        }
        if b.git_changed {
            println!("  git changed");
        }
        for p in &b.problems {
            println!("  problem {p:?}");
        }
    }
    std::process::ExitCode::SUCCESS
}
