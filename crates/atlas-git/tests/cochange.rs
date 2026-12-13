//! Co-change thresholds of SDD 6.1 at their boundaries, on hand-made
//! histories (no git needed).

use atlas_core::RepoPath;
use atlas_git::{CommitInfo, FileStat, History, Pair, cochange};

fn rp(s: &str) -> RepoPath {
    RepoPath::from_bytes(s.as_bytes().to_vec()).unwrap()
}

fn commit(n: u32, files: &[&str]) -> CommitInfo {
    CommitInfo {
        id: [n as u8; 20],
        time: i64::from(n),
        author: 0,
        lines_counted: true,
        files: files
            .iter()
            .map(|f| FileStat {
                path: rp(f),
                at_head: true,
                added: 1,
                removed: 0,
            })
            .collect(),
    }
}

fn history(commits: Vec<CommitInfo>) -> History {
    History {
        commits,
        authors: Vec::new(),
        head: [0; 20],
        complete: true,
        oldest_time: 0,
        merges: 0,
        blobs_skipped: 0,
        mailmap: false,
    }
}

fn live(paths: &[&str]) -> Vec<RepoPath> {
    paths.iter().map(|p| rp(p)).collect()
}

fn summary(pairs: &[Pair]) -> Vec<(String, String, u32)> {
    pairs
        .iter()
        .map(|p| {
            (
                p.a.display().to_string(),
                p.b.display().to_string(),
                p.shared,
            )
        })
        .collect()
}

/// `shared` commits touching both, then `alone_a` and `alone_b` touching
/// one each.
fn pair_history(shared: u32, alone_a: u32, alone_b: u32) -> History {
    let mut c = Vec::new();
    let mut n = 0;
    for _ in 0..shared {
        n += 1;
        c.push(commit(n, &["a", "b"]));
    }
    for _ in 0..alone_a {
        n += 1;
        c.push(commit(n, &["a"]));
    }
    for _ in 0..alone_b {
        n += 1;
        c.push(commit(n, &["b"]));
    }
    history(c)
}

#[test]
fn five_shared_commits_needed() {
    let l = live(&["a", "b"]);
    assert!(cochange(&pair_history(4, 0, 0), &l).is_empty());
    let p = cochange(&pair_history(5, 0, 0), &l);
    assert_eq!(summary(&p), [("a".into(), "b".into(), 5)]);
    assert_eq!(p[0].share_of_lesser, 1.0);
}

#[test]
fn thirty_percent_of_the_lesser_file() {
    let l = live(&["a", "b"]);
    // 6 shared of a's 20: exactly 30%; b has 100 commits.
    let p = cochange(&pair_history(6, 14, 94), &l);
    assert_eq!(p.len(), 1);
    assert!((p[0].share_of_lesser - 0.30).abs() < 1e-6);
    // 6 of 21 is 28.6%.
    assert!(cochange(&pair_history(6, 15, 94), &l).is_empty());
    // 29 of 100 and 30 of 100.
    assert!(cochange(&pair_history(29, 71, 71), &l).is_empty());
    assert_eq!(cochange(&pair_history(30, 70, 70), &l).len(), 1);
}

#[test]
fn commits_over_fifty_files_are_skipped_but_count_for_the_share() {
    let files: Vec<String> = (0..48).map(|i| format!("x{i:02}")).collect();
    let mut big: Vec<&str> = vec!["a", "b"];
    big.extend(files.iter().map(String::as_str));
    let mut all = big.clone();
    all.push("y");
    let l = live(&all);

    // 50 files: counted for pairs.
    let mut c: Vec<CommitInfo> = (1..=5).map(|n| commit(n, &big)).collect();
    let p = cochange(&history(c.clone()), &l);
    assert!(
        p.iter()
            .any(|p| p.a == rp("a") && p.b == rp("b") && p.shared == 5)
    );

    // 51 files: not counted for pairs.
    let mut big51 = big.clone();
    big51.push("y");
    let skipped: Vec<CommitInfo> = (1..=5).map(|n| commit(n, &big51)).collect();
    assert!(cochange(&history(skipped), &l).is_empty());

    // Five shared commits, and twelve 51-file commits that raise a's and
    // b's counts to 17 each: 5 / 17 is under 30%.
    c = (1..=5).map(|n| commit(n, &["a", "b"])).collect();
    c.extend((6..=17).map(|n| commit(n, &big51)));
    assert!(cochange(&history(c.clone()), &l).is_empty());
    // With eleven big commits a and b have 16 each: 5 / 16 passes.
    c.pop();
    let p = cochange(&history(c), &l);
    assert_eq!(summary(&p), [("a".into(), "b".into(), 5)]);
}

#[test]
fn files_not_alive_at_head_are_dropped_first() {
    // 51 files of which one is not alive: the commit has 50 and counts.
    let files: Vec<String> = (0..48).map(|i| format!("x{i:02}")).collect();
    let mut touched: Vec<&str> = vec!["a", "b", "dead"];
    touched.extend(files.iter().map(String::as_str));
    let mut alive: Vec<&str> = vec!["a", "b"];
    alive.extend(files.iter().map(String::as_str));
    let h = history((1..=5).map(|n| commit(n, &touched)).collect());
    let p = cochange(&h, &live(&alive));
    assert!(p.iter().any(|p| p.a == rp("a") && p.b == rp("b")));
    assert!(p.iter().all(|p| p.a != rp("dead") && p.b != rp("dead")));
}

#[test]
fn sorted_by_path_bytes() {
    let h = history(
        (1..=5)
            .map(|n| commit(n, &["src/b.rs", "Z.md", "src/a.rs"]))
            .collect(),
    );
    let p = cochange(&h, &live(&["src/a.rs", "src/b.rs", "Z.md"]));
    assert_eq!(
        summary(&p),
        [
            ("Z.md".into(), "src/a.rs".into(), 5),
            ("Z.md".into(), "src/b.rs".into(), 5),
            ("src/a.rs".into(), "src/b.rs".into(), 5),
        ]
    );
}

#[test]
fn changes_to_a_deleted_file_with_a_live_name_do_not_count() {
    let mut c: Vec<CommitInfo> = (1..=6).map(|n| commit(n, &["a", "b"])).collect();
    for ci in &mut c {
        // The old `a` was deleted; a new file has its name at HEAD.
        ci.files[0].at_head = false;
    }
    c.push(commit(7, &["a"]));
    assert!(cochange(&history(c), &live(&["a", "b"])).is_empty());
}
