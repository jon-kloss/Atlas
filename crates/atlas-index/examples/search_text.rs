//! Try the full-text index on an indexed folder (story #315).
//!
//! cargo run --release -p atlas-index --example search_text -- <folder>
//!     [--store FILE] [--limit N] [--columns ident,comment,string]
//!     [--queries FILE] [--prefix-last] [<words...>]
//!
//! The folder must have been indexed with the text index on (`atlas index
//! <folder>`, or the `index` example with `--store`). Without `--store` the
//! index is the one `atlas index` writes in the cache folder. Words in
//! double quotes are a phrase (quote them for the shell: `'"query set"'`); a
//! `*` right after a word makes it a prefix; `--prefix-last` treats the last
//! word as a prefix (search as you type).
//!
//! Prints each hit's score, columns, path, symbol and matching lines, and
//! the query time: the store query alone, and with the lines read from the
//! files. With `--queries FILE`, runs every non-empty line of the file as a
//! query and prints the median, p95 and max times instead.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use atlas_graph::Store;
use atlas_graph::text::{Columns, TextQuery};

fn usage() -> ExitCode {
    eprintln!(
        "usage: search_text <folder> [--store FILE] [--limit N] \
         [--columns ident,comment,string] [--queries FILE] [--prefix-last] [<words...>]"
    );
    ExitCode::from(2)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn main() -> ExitCode {
    quiet_on_closed_pipe();
    let mut args = std::env::args().skip(1);
    let mut folder: Option<PathBuf> = None;
    let mut store_path: Option<PathBuf> = None;
    let mut limit = 20u32;
    let mut columns = Columns::ALL;
    let mut queries: Option<PathBuf> = None;
    let mut prefix_last = false;
    let mut words: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--store" => match args.next() {
                Some(v) => store_path = Some(v.into()),
                None => return usage(),
            },
            "--limit" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => limit = n,
                None => return usage(),
            },
            "--prefix-last" => prefix_last = true,
            "--queries" => match args.next() {
                Some(v) => queries = Some(v.into()),
                None => return usage(),
            },
            "--columns" => {
                let Some(v) = args.next() else { return usage() };
                columns = Columns::NONE;
                for c in v.split(',') {
                    columns = columns.union(match c {
                        "ident" => Columns::IDENT,
                        "comment" => Columns::COMMENT,
                        "string" => Columns::STRING,
                        _ => return usage(),
                    });
                }
            }
            _ if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => words.push(a),
        }
    }
    let Some(folder) = folder.and_then(|f| f.canonicalize().ok()) else {
        return usage();
    };
    let db = match store_path {
        Some(p) => p,
        None => {
            let dir = atlas_graph::location::cache_root_from_env()
                .and_then(|c| atlas_graph::location::repo_dir_for(&c, &folder));
            match dir {
                Ok(d) => atlas_graph::location::index_path(&d),
                Err(e) => {
                    eprintln!("cache folder: {e}");
                    return ExitCode::FAILURE;
                }
            }
        }
    };
    let store = match Store::open_read_only(&db) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot open {}: {e}", db.display());
            return ExitCode::FAILURE;
        }
    };
    let filled = store
        .meta(atlas_graph::schema::meta_key::TEXT_INDEX)
        .ok()
        .flatten();
    if filled.as_deref() != Some("1") {
        eprintln!(
            "the text index of {} is not filled: run `atlas index` first",
            db.display()
        );
        return ExitCode::FAILURE;
    }
    println!("text index: {} rows", store.text_rows().unwrap_or(0));

    let run = |text: &str| -> Option<(Duration, Duration, Vec<atlas_graph::TextHit>)> {
        let q = TextQuery {
            columns,
            prefix_last,
            ..TextQuery::new(text, limit)
        };
        let t = Instant::now();
        let plain = store.search_text(&q);
        let store_only = t.elapsed();
        let t = Instant::now();
        let hits = atlas_index::text::search(&store, &folder, &q);
        let with_lines = t.elapsed();
        match (plain, hits) {
            (Ok(_), Ok(h)) => Some((store_only, with_lines, h)),
            (Err(e), _) | (_, Err(e)) => {
                eprintln!("query {text:?} failed: {e}");
                None
            }
        }
    };

    if let Some(file) = queries {
        let Ok(list) = std::fs::read_to_string(&file) else {
            eprintln!("cannot read {}", file.display());
            return ExitCode::FAILURE;
        };
        let mut store_t = Vec::new();
        let mut full_t = Vec::new();
        for q in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let Some((a, b, hits)) = run(q) else {
                return ExitCode::FAILURE;
            };
            println!(
                "{:>8.2} ms {:>8.2} ms {:>4} hits  {q}",
                ms(a),
                ms(b),
                hits.len()
            );
            store_t.push(ms(a));
            full_t.push(ms(b));
        }
        for (name, mut v) in [("store query", store_t), ("with lines", full_t)] {
            if v.is_empty() {
                continue;
            }
            v.sort_by(f64::total_cmp);
            let at = |p: f64| v[((v.len() as f64 - 1.0) * p).round() as usize];
            println!(
                "{name}: {} queries, median {:.2} ms, p95 {:.2} ms, max {:.2} ms",
                v.len(),
                at(0.5),
                at(0.95),
                at(1.0)
            );
        }
        return ExitCode::SUCCESS;
    }

    let text = words.join(" ");
    let Some((a, b, hits)) = run(&text) else {
        return ExitCode::FAILURE;
    };
    println!(
        "query {text:?}: {} hits, {:.2} ms in the store, {:.2} ms with lines",
        hits.len(),
        ms(a),
        ms(b)
    );
    for h in hits {
        let node = store.node(h.node).ok().flatten();
        let file = node
            .as_ref()
            .and_then(|n| n.file)
            .and_then(|f| store.node(f).ok().flatten());
        let path = file
            .as_ref()
            .or(node.as_ref())
            .map(|n| String::from_utf8_lossy(n.path.as_bytes()).into_owned())
            .unwrap_or_default();
        let symbol = match &node {
            Some(n) if n.file != Some(n.id) && n.file.is_some() => n.name.clone(),
            _ => "(file)".into(),
        };
        let mut cols = Vec::new();
        for (c, name) in [
            (Columns::IDENT, "ident"),
            (Columns::COMMENT, "comment"),
            (Columns::STRING, "string"),
        ] {
            if h.columns.contains(c) {
                cols.push(name);
            }
        }
        let lines: Vec<String> = h.lines.iter().map(u32::to_string).collect();
        println!(
            "{:>8.3}  {:<20} {path}:{}  {symbol}  ({} of {} lines)",
            h.score,
            cols.join(","),
            lines.join(","),
            h.lines.len(),
            h.matching_lines
        );
    }
    ExitCode::SUCCESS
}

/// A closed output pipe (`| head`) ends the program quietly with 141, not a panic (#378).
fn quiet_on_closed_pipe() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let p = info.payload();
        let msg = p
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| p.downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.starts_with("failed printing to std") {
            std::process::exit(141);
        }
        default(info);
    }));
}
