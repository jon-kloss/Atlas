//! Files that change together (SDD 6.1, "Changes with").
//!
//! Over the whole walked history, skipping commits that touch more than 50
//! files, two files qualify when they share at least 5 commits and those
//! shared commits are at least 30% of the commits of the less-changed file.
//! Only files alive at `HEAD` count, and a commit's file count is taken
//! after dropping the others. A file's commit count for the 30% rule counts
//! all its commits, those over 50 files included. Merge commits are not in
//! the history, so they count for nothing.

use std::collections::HashMap;

use atlas_core::RepoPath;

use crate::History;

/// Commits touching more files than this are skipped for pairs.
pub const MAX_FILES_PER_COMMIT: usize = 50;

/// The least number of shared commits for a pair.
pub const MIN_SHARED: u32 = 5;

/// The least share of the less-changed file's commits, in percent.
pub const MIN_SHARE: u32 = 30;

/// Two files that change together; `a < b` by path bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub a: RepoPath,
    pub b: RepoPath,
    /// Commits touching both.
    pub shared: u32,
    /// `shared` over the commit count of the file with fewer commits.
    pub share_of_lesser: f32,
}

/// Pairs of files alive at `HEAD` (`live_paths`, in any order) that change
/// together, sorted by `(a, b)`.
pub fn cochange(history: &History, live_paths: &[RepoPath]) -> Vec<Pair> {
    let mut live: Vec<&RepoPath> = live_paths.iter().collect();
    live.sort();
    live.dedup();
    let index: HashMap<&RepoPath, u32> = live
        .iter()
        .enumerate()
        .map(|(i, p)| (*p, i as u32))
        .collect();
    let mut commits_of = vec![0u32; live.len()];
    let mut pairs: HashMap<u64, u32> = HashMap::new();
    let mut ids: Vec<u32> = Vec::new();
    for c in &history.commits {
        ids.clear();
        // A file deleted before HEAD can share a path with a live one.
        ids.extend(
            c.files
                .iter()
                .filter(|f| f.at_head)
                .filter_map(|f| index.get(&f.path).copied()),
        );
        ids.sort_unstable();
        ids.dedup();
        for &i in &ids {
            commits_of[i as usize] += 1;
        }
        if ids.len() < 2 || ids.len() > MAX_FILES_PER_COMMIT {
            continue;
        }
        for (k, &a) in ids.iter().enumerate() {
            for &b in &ids[k + 1..] {
                *pairs
                    .entry((u64::from(a) << 32) | u64::from(b))
                    .or_insert(0) += 1;
            }
        }
    }
    let mut out: Vec<(u64, u32, u32)> = pairs
        .into_iter()
        .filter_map(|(key, shared)| {
            let (a, b) = ((key >> 32) as usize, (key & 0xffff_ffff) as usize);
            let lesser = commits_of[a].min(commits_of[b]);
            (shared >= MIN_SHARED
                && u64::from(shared) * 100 >= u64::from(MIN_SHARE) * u64::from(lesser))
            .then_some((key, shared, lesser))
        })
        .collect();
    out.sort_unstable_by_key(|&(key, ..)| key);
    out.into_iter()
        .map(|(key, shared, lesser)| Pair {
            a: live[(key >> 32) as usize].clone(),
            b: live[(key & 0xffff_ffff) as usize].clone(),
            shared,
            share_of_lesser: shared as f32 / lesser as f32,
        })
        .collect()
}
