//! Cold-index a folder, store its git history, and report the time split,
//! the rows and bytes per table, and the cost of a windowed read.
//!
//! cargo run --release -p atlas-index --example history -- <folder>
//!     [--threads N] [--blame] [--again]
//!
//! The index goes to a temporary folder that is removed afterwards.
//! `--again` runs the history a second time on the same store (the
//! up-to-date path). Prints counts and sizes only, never author data.
//! Measurements are for reports only, never a gate number.

use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use atlas_graph::Store;
use atlas_index::{BlameMode, HistoryOptions, IndexOptions, index_cold, index_history};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut folder = None;
    let mut threads = 0usize;
    let mut blame = false;
    let mut again = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--threads" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => threads = n,
                None => return usage(),
            },
            "--blame" => blame = true,
            "--again" => again = true,
            s if !s.starts_with("--") && folder.is_none() => folder = Some(s.to_string()),
            _ => return usage(),
        }
    }
    let Some(folder) = folder else {
        return usage();
    };
    let threads = if threads == 0 {
        std::thread::available_parallelism().map_or(1, |n| n.get())
    } else {
        threads
    };
    let root = Path::new(&folder);
    if let Err(e) = check_folder(root) {
        eprintln!("history: {e}");
        return ExitCode::from(2);
    }
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("index.sqlite");
    let mut store = Store::create(&path).unwrap();
    let cancel = AtomicBool::new(false);
    let t = Instant::now();
    let sum = index_cold(
        &IndexOptions {
            threads,
            ..IndexOptions::new(root)
        },
        &mut store,
        &|_| {},
        &cancel,
    )
    .unwrap();
    println!(
        "cold index: {:.2}s, {} files, {} source bytes",
        t.elapsed().as_secs_f64(),
        sum.files,
        sum.source_bytes
    );
    let base_bytes: u64 = table_total(&store);

    for round in 0..(1 + u32::from(again)) {
        let t = Instant::now();
        let h = index_history(
            root,
            &HistoryOptions {
                threads,
                blame: if blame {
                    BlameMode::All
                } else {
                    BlameMode::Off
                },
            },
            &mut store,
            &|_| {},
            &cancel,
        )
        .unwrap();
        println!(
            "history run {round}: {:?}, total {:.2}s (walk {:.2}s, write {:.2}s, blame {:.2}s)",
            h.run,
            t.elapsed().as_secs_f64(),
            h.walk_ms / 1e3,
            h.write_ms / 1e3,
            h.blame_ms / 1e3
        );
        println!(
            "  commits {}, rows {}, authors {}, pairs {}, blamed files {}, complete {}",
            h.commits, h.rows, h.authors, h.pairs, h.blamed_files, h.complete
        );
    }
    let conn = store.raw_connection();
    let count = |t: &str| -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    };
    let bytes = store.table_bytes().unwrap();
    let of = |names: &[&str]| -> u64 {
        bytes
            .iter()
            .filter(|(n, _)| names.contains(&n.as_str()))
            .map(|(_, b)| b)
            .sum()
    };
    let share = |b: u64, rows: i64| share_text(b, rows, sum.source_bytes);
    for (table, names) in [
        ("history", &["history", "history_file"][..]),
        ("author", &["author"]),
        ("blame", &["blame", "sqlite_autoindex_blame_1"]),
    ] {
        let b = of(names);
        let rows = count(table);
        println!(
            "table {table}: {rows} rows, {b} bytes, {} of source",
            share(b, rows)
        );
    }
    let changes_with: i64 = conn
        .query_row("SELECT count(*) FROM edge WHERE kind = 12", [], |r| {
            r.get(0)
        })
        .unwrap();
    println!("edge kind 12 (changes with): {changes_with} rows");
    let after = table_total(&store);
    println!(
        "store: {base_bytes} bytes before history, {after} after (+{} of source)",
        share(after.saturating_sub(base_bytes), count("history"))
    );
    for (label, cutoff) in [
        ("all time", i64::MIN),
        ("last 90 days of the history", newest(&store) - 90 * 86_400),
    ] {
        let t = Instant::now();
        let r = store.churn_since(cutoff).unwrap();
        println!(
            "churn_since({label}): {} files, {:.2} ms",
            r.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
    }
    ExitCode::SUCCESS
}

fn table_total(store: &Store) -> u64 {
    store.table_bytes().unwrap().iter().map(|(_, b)| b).sum()
}

fn newest(store: &Store) -> i64 {
    store
        .raw_connection()
        .query_row(
            "SELECT coalesce(max(commit_time), 0) FROM history",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

/// The folder must exist and be a directory.
fn check_folder(root: &Path) -> Result<(), String> {
    if root.is_dir() {
        Ok(())
    } else {
        Err(format!("not a folder: {}", root.display()))
    }
}

/// A share of the source size, or `n/a` when there is no history or the
/// source is too small for a share to mean anything.
fn share_text(bytes: u64, history_rows: i64, source_bytes: u64) -> String {
    if history_rows == 0 || source_bytes < 1_000_000 {
        "n/a".to_string()
    } else {
        format!("{:.2}%", 100.0 * bytes as f64 / source_bytes as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_folder_is_an_error() {
        assert!(check_folder(Path::new("/path/that/does/not/exist")).is_err());
        assert!(check_folder(Path::new(env!("CARGO_MANIFEST_DIR"))).is_ok());
    }

    #[test]
    fn no_share_for_empty_history_or_tiny_source() {
        assert_eq!(share_text(4096, 0, 10_000_000), "n/a");
        assert_eq!(share_text(4096, 5, 9), "n/a");
        assert_eq!(share_text(500_000, 5, 10_000_000), "5.00%");
    }
}

fn usage() -> ExitCode {
    eprintln!("usage: history <folder> [--threads N] [--blame] [--again]");
    ExitCode::from(2)
}
