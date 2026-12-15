//! Opens a folder the way `atlas-app <folder>` does, without a window, and
//! prints the timing line (#125): cold the first time, warm after.
//!
//! `cargo run --release -p atlas-app --example open -- <folder> [--cache <dir>] [--times N] [--links]`
//!
//! `--cache` sets the cache folder (default: the OS cache folder, SDD 18.4);
//! `--times N` opens N times in a row (default 2: cold, then warm). Delete the
//! cache folder's entry for the repository to measure a cold open again.
//! `--links` (#422) opens with the live index, as the app does, waits after
//! Ready until the connections are found and measured, and prints
//! `atlas links: links_ms= measured_ms= edges=` (ms from the open).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_api::{IndexPhase, LensId, Theme};
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::{OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, validate_root};

/// How long an Off may stand before the live index has started.
const OFF_GRACE: Duration = Duration::from_secs(120);

const USAGE: &str = "usage: open <folder> [--cache <dir>] [--times N] [--links]";

fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut folder = None;
    let mut cache = None;
    let mut times = 2u32;
    let mut links = false;
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--cache") => {
                cache = Some(
                    args.next()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| fail("--cache needs a folder")),
                );
            }
            Some("--times") => {
                times = args
                    .next()
                    .and_then(|v| v.to_str().and_then(|v| v.parse().ok()))
                    .unwrap_or_else(|| fail("--times needs a whole number"));
            }
            Some("--links") => links = true,
            Some(s) if s.starts_with('-') => fail(&format!("unknown argument {s}")),
            _ if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => fail("one folder at a time"),
        }
    }
    let folder = folder.unwrap_or_else(|| fail("no folder given"));
    let root = validate_root(&folder).unwrap_or_else(|e| fail(&e.message));
    let cache_root = match cache {
        Some(c) => c,
        None => {
            atlas_graph::location::cache_root_from_env().unwrap_or_else(|e| fail(&e.to_string()))
        }
    };
    for _ in 0..times {
        let options = RepoOptions {
            cache_root: cache_root.clone(),
            pipeline: Arc::new(ColdIndex::default()),
            lens: LensId::Structure,
            theme: Theme::Night,
            live: if links {
                Arc::new(atlas_app::repo::live::Watching::default())
            } else {
                Arc::new(atlas_app::repo::live::NoLive)
            },
        };
        let mut repo = OpenRepo::open(root.clone(), options, Arc::new(|| {})).unwrap_or_else(|e| {
            fail(&format!("could not start: {e}"));
        });
        let started = Instant::now();
        let mut done = false;
        let (mut linked, mut measured, mut edges) = (None, None, 0);
        // The driver publishes an initial Off before the live index starts;
        // Off is a failure only after a later phase was seen, or when no
        // later phase comes within OFF_GRACE.
        let mut started_live = false;
        while !done || (links && measured.is_none()) {
            repo.drain(|u| match u {
                RepoUpdate::Links(l) => {
                    let ms = started.elapsed().as_secs_f64() * 1e3;
                    if l.phase == atlas_api::LinksPhase::Off {
                        if !links || started_live || started.elapsed() > OFF_GRACE {
                            fail("the connections are off");
                        }
                    } else {
                        started_live = true;
                    }
                    if done && l.phase == atlas_api::LinksPhase::Ready {
                        linked.get_or_insert(ms);
                        if l.measures_current {
                            measured = Some(ms);
                            edges = l.edges;
                        }
                    }
                }
                RepoUpdate::Index(s) if s.phase == IndexPhase::Error => {
                    let e = s.error.map(|e| e.message).unwrap_or_default();
                    fail(&format!("index error: {e}"));
                }
                // The timing line is printed by the session itself.
                RepoUpdate::Ready { .. } => done = true,
                _ => {}
            });
            if started.elapsed() > Duration::from_secs(3600) {
                fail("not ready after an hour");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        if let Some(m) = measured {
            println!(
                "atlas links: links_ms={:.0} measured_ms={m:.0} edges={edges}",
                linked.unwrap_or(m)
            );
        }
        repo.session.shutdown(SHUTDOWN_LIMIT);
    }
    // Peak resident memory of the whole run (Linux), for the report.
    if let Some(peak) = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .map(str::to_owned)
        })
    {
        println!(
            "open: peak resident {}",
            peak.trim_start_matches("VmHWM:").trim()
        );
    }
}

fn fail(message: &str) -> ! {
    eprintln!("open: {message}\n{USAGE}");
    std::process::exit(2);
}
