//! Idle cost of the watcher. Its own test binary, so no other test shares the
//! process CPU time it reads.

#![cfg(target_os = "linux")]

use std::sync::Arc;
use std::time::Duration;

use atlas_core::RepoConfig;
use atlas_walk::{WalkRules, WatchMode, Watcher};

/// CPU time of this process in clock ticks (user plus system), from /proc.
fn cpu_ticks() -> u64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    // Fields after the parenthesised name; utime and stime are 14 and 15 overall.
    let rest = &s[s.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

#[test]
fn ten_idle_seconds_cost_no_measurable_cpu() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..50 {
        std::fs::create_dir(dir.path().join(format!("d{i}"))).unwrap();
    }
    let (rules, _) = WalkRules::new(dir.path(), &[], &RepoConfig::default());
    let w = Watcher::start(dir.path(), Arc::new(rules), WatchMode::Native, |_| {}).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let before = cpu_ticks();
    std::thread::sleep(Duration::from_secs(10));
    let used = cpu_ticks() - before;
    w.stop();
    // 100 ticks per second: 10 ticks is 1% of the ten seconds. Expect 0.
    assert!(used <= 2, "{used} ticks of CPU in 10 idle seconds");
}
