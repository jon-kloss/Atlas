//! Save-to-map timing without a window (#141): opens a folder the way
//! `atlas-app <folder>` does, with the real watcher, then rewrites one file
//! `--saves` times and measures each save until its change is on the map
//! (the scene diff and the change applied by the stand-in main thread).
//!
//! `cargo run --release -p atlas-app --example live_update -- <folder> --file <path in the folder> [--saves N] [--cache <dir>]`
//!
//! It WRITES to `--file` (a comment line is added and removed in turn) and
//! puts the file's first content back at the end: run it on a copy of a
//! repository. The session prints one `atlas update:` line per run; this
//! example prints the save-to-map summary. The SDD 19 budget (150 ms from
//! the save to the map) includes presenting the frame, which needs a window
//! and is not part of this number.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_api::{IndexPhase, LensId, Theme};
use atlas_app::repo::live::{UpdateTiming, Watching};
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::{OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, validate_root};

const USAGE: &str =
    "usage: live_update <folder> --file <path in the folder> [--saves N] [--cache <dir>]";

fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut folder = None;
    let mut file = None;
    let mut cache = None;
    let mut saves = 50u32;
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--file") => {
                file = Some(args.next().unwrap_or_else(|| fail("--file needs a path")));
            }
            Some("--cache") => {
                cache = Some(PathBuf::from(
                    args.next()
                        .unwrap_or_else(|| fail("--cache needs a folder")),
                ));
            }
            Some("--saves") => {
                saves = args
                    .next()
                    .and_then(|v| v.to_str().and_then(|v| v.parse().ok()))
                    .filter(|&n| n > 0)
                    .unwrap_or_else(|| fail("--saves needs a whole number over 0"));
            }
            Some(s) if s.starts_with('-') => fail(&format!("unknown argument {s}")),
            _ if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => fail("one folder at a time"),
        }
    }
    let folder = folder.unwrap_or_else(|| fail("no folder given"));
    let rel = file.unwrap_or_else(|| fail("no --file given"));
    let root = validate_root(&folder).unwrap_or_else(|e| fail(&e.message));
    let path = root.join(&rel);
    let original = std::fs::read(&path)
        .unwrap_or_else(|e| fail(&format!("cannot read {}: {e}", path.display())));
    let cache_root = match cache {
        Some(c) => c,
        None => {
            atlas_graph::location::cache_root_from_env().unwrap_or_else(|e| fail(&e.to_string()))
        }
    };
    let options = RepoOptions {
        cache_root,
        pipeline: Arc::new(ColdIndex::default()),
        lens: LensId::Structure,
        theme: Theme::Night,
        live: Arc::new(Watching::default()),
    };
    let mut repo = OpenRepo::open(root.clone(), options, Arc::new(|| {}))
        .unwrap_or_else(|e| fail(&format!("could not start: {e}")));

    // Ready, with live updates on.
    let mut live = None;
    let mut ready = false;
    let started = Instant::now();
    while !(ready && live.is_some()) {
        repo.drain(|u| match u {
            RepoUpdate::Index(s) if s.phase == IndexPhase::Error => {
                let e = s.error.map(|e| e.message).unwrap_or_default();
                fail(&format!("index error: {e}"));
            }
            RepoUpdate::Index(s) => ready = s.phase == IndexPhase::Ready,
            RepoUpdate::Live(l) => live = Some(l),
            _ => {}
        });
        if started.elapsed() > Duration::from_secs(3600) {
            fail("not ready after an hour");
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let live = live.unwrap_or_else(|| fail("no live status"));
    if !live.on {
        fail(&format!(
            "live updates are off: {}",
            live.reason.unwrap_or_default()
        ));
    }
    // The catch-up after the open, and the watches settling.
    settle(&mut repo, Duration::from_millis(500));

    let mut totals = Vec::new();
    let mut runs: Vec<UpdateTiming> = Vec::new();
    for k in 0..saves {
        let mut body = original.clone();
        if k % 2 == 0 {
            body.extend_from_slice(format!("\n// atlas live_update {k}\n").as_bytes());
        }
        let t = Instant::now();
        std::fs::write(&path, &body).unwrap_or_else(|e| fail(&format!("cannot write: {e}")));
        let mut done = false;
        while !done {
            repo.drain(|u| {
                if let RepoUpdate::Changed(_) = u {
                    done = true;
                }
            });
            if t.elapsed() > Duration::from_secs(60) {
                restore(&path, &original);
                fail("a save did not reach the map within a minute");
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        totals.push(t.elapsed().as_secs_f64() * 1e3);
        if let Some(u) = repo.update_timing {
            runs.push(u);
        }
        // Let any trailing work (floors) finish before the next save.
        settle(&mut repo, Duration::from_millis(150));
    }
    restore(&path, &original);
    settle(&mut repo, Duration::from_millis(300));
    repo.session.shutdown(SHUTDOWN_LIMIT);

    let stat = |mut v: Vec<f64>| -> String {
        v.sort_by(f64::total_cmp);
        let at = |p: f64| v[((v.len() as f64 - 1.0) * p).round() as usize];
        format!(
            "median={:.1} p95={:.1} max={:.1}",
            at(0.5),
            at(0.95),
            v[v.len() - 1]
        )
    };
    println!("live_update: saves={saves}");
    println!("  save_to_map_ms    {}", stat(totals));
    if !runs.is_empty() {
        println!(
            "  watch_to_index_ms {}",
            stat(runs.iter().map(|r| r.watch_to_index_ms).collect())
        );
        println!(
            "  index_ms          {}",
            stat(runs.iter().map(|r| r.index_ms).collect())
        );
        println!(
            "  apply_ms          {}",
            stat(runs.iter().filter_map(|r| r.apply_ms).collect())
        );
    }
}

/// Drains updates for `d`.
fn settle(repo: &mut OpenRepo, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        repo.drain(|_| {});
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn restore(path: &std::path::Path, original: &[u8]) {
    if let Err(e) = std::fs::write(path, original) {
        eprintln!("live_update: could not restore {}: {e}", path.display());
    }
}

fn fail(message: &str) -> ! {
    eprintln!("live_update: {message}\n{USAGE}");
    std::process::exit(2);
}
