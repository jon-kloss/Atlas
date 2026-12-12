//! `cargo run --release -p atlas-git --example changes -- <folder> [<commit>] [--replay N] [--loose F]`
//!
//! Without `--replay`: the changes of one commit (default `HEAD`, a full
//! 40-character id otherwise) against its first parent, renames detected,
//! one line each, like `git show --name-status -M`.
//!
//! With `--replay N`: times `changes_between` for each of the newest N
//! commits on the first-parent chain from the commit against its first
//! parent, and counts the renames git's 50% threshold misses: pairs found
//! with the looser threshold `--loose` (default 0.3) but not at 50%, and
//! deletions and additions in one commit that share a file name. Each
//! timed call is the whole public call, which opens its own thread-local
//! repository with an empty object cache, as a replay caller would see it.
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use atlas_git::{FileChange, changes_between, changes_between_with_similarity, first_parent_chain};

fn parse_id(s: &str) -> Option<[u8; 20]> {
    if s.len() != 40 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 20];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

fn hex(id: &[u8; 20]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(1);
}

fn usage() -> ! {
    eprintln!("usage: changes <folder> [<commit>] [--replay N] [--loose F]");
    std::process::exit(2);
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut folder = None;
    let mut commit = None;
    let mut replay = None;
    let mut loose = 0.3f32;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--replay" => {
                replay = Some(
                    args.next()
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or_else(|| usage()),
                )
            }
            "--loose" => {
                loose = args
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| (0.0..=1.0).contains(v))
                    .unwrap_or_else(|| usage())
            }
            _ if folder.is_none() => folder = Some(a),
            _ if commit.is_none() => commit = Some(parse_id(&a).unwrap_or_else(|| usage())),
            _ => usage(),
        }
    }
    let Some(folder) = folder else { usage() };
    let repo = match atlas_git::open(Path::new(&folder)) {
        Ok(Some(r)) => r,
        Ok(None) => fail("no git repository there"),
        Err(e) => fail(e),
    };
    let tip = match commit {
        Some(c) => c,
        None => match repo.info() {
            Ok(info) => info.head.unwrap_or_else(|| fail("no commit")),
            Err(e) => fail(e),
        },
    };

    let Some(n) = replay else {
        let chain = first_parent_chain(&repo, tip, 2).unwrap_or_else(|e| fail(e));
        let parent = chain.get(1).copied();
        for c in changes_between(&repo, parent, tip).unwrap_or_else(|e| fail(e)) {
            match c {
                FileChange::Added { path, .. } => println!("A\t{}", path.display()),
                FileChange::Deleted { path } => println!("D\t{}", path.display()),
                FileChange::Modified { path, .. } => println!("M\t{}", path.display()),
                FileChange::Renamed {
                    from, to, modified, ..
                } => println!(
                    "R{}\t{}\t{}",
                    if modified { "" } else { "100" },
                    from.display(),
                    to.display()
                ),
            }
        }
        return;
    };

    // One more than asked, so the oldest of the N has its parent.
    let chain = first_parent_chain(&repo, tip, n.saturating_add(1)).unwrap_or_else(|e| fail(e));
    let mut times_us = Vec::new();
    let (mut files, mut renames, mut under, mut same_name) = (0u64, 0u64, 0u64, 0u64);
    for (i, &c) in chain.iter().enumerate().take(n) {
        let parent = chain.get(i + 1).copied();
        let start = Instant::now();
        let changes = changes_between(&repo, parent, c).unwrap_or_else(|e| fail(e));
        times_us.push(start.elapsed().as_secs_f64() * 1e6);
        files += changes.len() as u64;
        let found = changes
            .iter()
            .filter(|c| matches!(c, FileChange::Renamed { .. }))
            .count() as u64;
        renames += found;
        let looser =
            changes_between_with_similarity(&repo, parent, c, loose).unwrap_or_else(|e| fail(e));
        let found_loose = looser
            .iter()
            .filter(|c| matches!(c, FileChange::Renamed { .. }))
            .count() as u64;
        if found_loose > found {
            under += found_loose - found;
            eprintln!(
                "{}: {} rename(s) under 50% found at {:.0}%",
                hex(&c),
                found_loose - found,
                loose * 100.0
            );
        }
        // Deletions and additions sharing a file name.
        let mut names: BTreeMap<Vec<u8>, (u32, u32)> = BTreeMap::new();
        for ch in &changes {
            match ch {
                FileChange::Deleted { path } => {
                    names
                        .entry(path.file_name().unwrap_or_default().to_vec())
                        .or_default()
                        .0 += 1
                }
                FileChange::Added { path, .. } => {
                    names
                        .entry(path.file_name().unwrap_or_default().to_vec())
                        .or_default()
                        .1 += 1
                }
                _ => {}
            }
        }
        same_name += names.values().map(|&(d, a)| d.min(a) as u64).sum::<u64>();
    }
    let walked = times_us.len();
    let total: f64 = times_us.iter().sum();
    times_us.sort_by(f64::total_cmp);
    let pick = |q: f64| {
        times_us
            .get(((walked as f64 * q).ceil() as usize).saturating_sub(1))
            .copied()
            .unwrap_or(0.0)
    };
    println!("commits: {walked} (first-parent chain from {})", hex(&tip));
    println!("changed files: {files}");
    println!("renames at 50%: {renames}");
    println!(
        "renames under 50% (found at {:.0}%): {under}",
        loose * 100.0
    );
    println!("unpaired deletion and addition with the same file name: {same_name}");
    println!(
        "changes_between per commit: median {:.0} us, p99 {:.0} us, max {:.0} us, total {:.1} ms",
        pick(0.5),
        pick(0.99),
        pick(1.0),
        total / 1000.0
    );
}
