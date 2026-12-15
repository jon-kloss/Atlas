//! Save-to-map timing without a window (#141): opens a folder the way
//! `atlas-app <folder>` does, with the real watcher, then rewrites one file
//! `--saves` times and measures each save until its change is on the map
//! (the scene diff and the change applied by the stand-in main thread).
//!
//! `cargo run --release -p atlas-app --example live_update -- <folder> --file <path in the folder> [--saves N] [--cache <dir>] [--via-save] [--no-links]`
//!
//! `--via-save` writes through the code panel's save (`Files::save`, #142:
//! hash check, conversion, write in place, sync) and starts each timing
//! when the save returns, the way `save_file` answers the page.
//!
//! It WRITES to `--file` (a comment line is added and removed in turn) and
//! puts the file's first content back at the end: run it on a copy of a
//! repository. The session prints one `atlas update:` line per run; this
//! example prints the save-to-map summary. The SDD 19 budget (150 ms from
//! the save to the map) includes presenting the frame, which needs a window
//! and is not part of this number. Links are on, as in the app (#422): the
//! saves start once the connections are found and measured. `--no-links`
//! keeps them off, for comparison. `--report <file> --host-label <label>`
//! (#476) also writes the M2 gate's `live-update` report.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use atlas_api::{IndexPhase, LensId, Theme};
use atlas_app::repo::live::{UpdateTiming, Watching};
use atlas_app::repo::pipeline::ColdIndex;
use atlas_app::repo::{OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, validate_root};

const USAGE: &str = "usage: live_update <folder> --file <path in the folder> [--saves N] [--cache <dir>] [--via-save] [--no-links] [--report <file> --host-label <label>]";

/// The one file `--via-save` writes, as node 1.
struct OneFile(atlas_app::api::FileEntry);

impl atlas_app::api::NodePaths for OneFile {
    fn file(&self, node: atlas_core::NodeId) -> Option<atlas_app::api::FileEntry> {
        (node.0 == 1).then(|| self.0.clone())
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut folder = None;
    let mut file = None;
    let mut cache = None;
    let mut saves = 50u32;
    let mut via_save = false;
    let mut links = true;
    let mut report = None;
    let mut label = None;
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--via-save") => via_save = true,
            Some("--no-links") => links = false,
            Some("--report") => {
                report = Some(PathBuf::from(
                    args.next().unwrap_or_else(|| fail("--report needs a file")),
                ));
            }
            Some("--host-label") => {
                label = Some(
                    args.next()
                        .and_then(|v| v.to_str().map(str::to_owned))
                        .unwrap_or_else(|| fail("--host-label needs a label")),
                );
            }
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
    if report.is_some() != label.is_some() {
        fail("--report and --host-label go together");
    }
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
        live: Arc::new(Watching {
            links,
            // The history walk would compete with the saves being timed.
            history: false,
            ..Watching::default()
        }),
    };
    let mut repo = OpenRepo::open(root.clone(), options, Arc::new(|| {}))
        .unwrap_or_else(|e| fail(&format!("could not start: {e}")));

    // Ready, with live updates on.
    let mut live = None;
    let mut ready = false;
    let started = Instant::now();
    // With links (#422): also until the connections are found and measured,
    // so the saves time the steady state, not the open's background pass.
    let mut linked = false;
    let mut city_files = 0u64;
    while !(ready && live.is_some() && linked) {
        repo.drain(|u| match u {
            RepoUpdate::Index(s) if s.phase == IndexPhase::Error => {
                let e = s.error.map(|e| e.message).unwrap_or_default();
                fail(&format!("index error: {e}"));
            }
            RepoUpdate::Index(s) => ready = s.phase == IndexPhase::Ready,
            RepoUpdate::Live(l) => live = Some(l),
            RepoUpdate::City { files, .. } => city_files = files as u64,
            RepoUpdate::Links(l) => {
                linked = l.phase == atlas_api::LinksPhase::Off
                    || (l.phase == atlas_api::LinksPhase::Ready && l.measures_current);
            }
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

    let files = via_save.then(|| {
        atlas_app::files::Files::new(
            Arc::new(OneFile(atlas_app::api::FileEntry {
                path: path.clone(),
                root: root.clone(),
                name: String::new(),
                asset: false,
            })),
            Box::new(|_| {}),
        )
    });
    let one = atlas_core::NodeId(1);
    let original_text = files.as_ref().map(|f| {
        let (_, read) = f.read(one).unwrap_or_else(|e| fail(&e.message));
        if read.facts.read_only.is_some() {
            fail("the file is read-only in the code panel");
        }
        read.text.unwrap_or_default()
    });
    let mut totals = Vec::new();
    let mut save_ms = Vec::new();
    let mut runs: Vec<UpdateTiming> = Vec::new();
    for k in 0..saves {
        let mut body = original.clone();
        let line = format!("\n// atlas live_update {k}\n");
        if k % 2 == 0 {
            body.extend_from_slice(line.as_bytes());
        }
        let t = match (&files, &original_text) {
            (Some(f), Some(text)) => {
                let text = if k % 2 == 0 {
                    format!("{text}{line}")
                } else {
                    text.clone()
                };
                let (_, read) = f.read(one).unwrap_or_else(|e| fail(&e.message));
                let s = Instant::now();
                let out = f
                    .save(one, Some(read.facts.hash), &text)
                    .unwrap_or_else(|e| fail(&e.message));
                if !matches!(out, atlas_api::SaveOutcome::Saved { .. }) {
                    restore(&path, &original);
                    fail(&format!("save answered {out:?}"));
                }
                save_ms.push(s.elapsed().as_secs_f64() * 1e3);
                Instant::now()
            }
            _ => {
                let t = Instant::now();
                std::fs::write(&path, &body)
                    .unwrap_or_else(|e| fail(&format!("cannot write: {e}")));
                t
            }
        };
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
        // The open's catch-up (#273) is not a save.
        if let Some(u) = repo.update_timing.filter(|u| !u.catch_up) {
            runs.push(u);
        }
        // Let any trailing work (floors) finish before the next save.
        settle(&mut repo, Duration::from_millis(150));
    }
    restore(&path, &original);
    settle(&mut repo, Duration::from_millis(300));
    repo.session.shutdown(SHUTDOWN_LIMIT);

    if let (Some(file), Some(label)) = (&report, &label) {
        let input = atlas_bench::suites::app_timing::LiveInput {
            repo_name: root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            files: city_files,
            links,
            via_save,
            save_to_map_ms: totals.clone(),
            save_file_ms: save_ms.clone(),
            watch_to_index_ms: runs.iter().map(|r| r.watch_to_index_ms).collect(),
            index_ms: runs.iter().map(|r| r.index_ms).collect(),
            apply_ms: runs.iter().filter_map(|r| r.apply_ms).collect(),
        };
        let ctx = atlas_bench::Context::new(label).unwrap_or_else(|e| fail(&e.to_string()));
        let json = atlas_bench::suites::app_timing::live_update_report(&ctx, &input)
            .and_then(|r| r.to_json())
            .unwrap_or_else(|e| fail(&e.to_string()));
        std::fs::write(file, json)
            .unwrap_or_else(|e| fail(&format!("cannot write the report: {e}")));
        println!("live_update: report written ({label})");
    }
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
    println!("live_update: saves={saves} via_save={via_save}");
    if !save_ms.is_empty() {
        println!("  save_file_ms      {}", stat(save_ms));
    }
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
