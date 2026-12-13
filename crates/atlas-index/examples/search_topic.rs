//! Try topic search on an indexed folder (story #347).
//!
//! cargo run --release -p atlas-index --example search_topic -- <folder>
//!     [--store FILE] [--limit N] [--per-group N] [--repeat N] [--list] [<words...>]
//!
//! The folder must have been indexed (`atlas index <folder>`, or the `index`
//! example with `--store`); with the text index on, identifier, comment,
//! string and import evidence are found too. Without `--store` the index is
//! the one `atlas index` writes in the cache folder. The folder's
//! `.atlas/topics.toml` is applied when present; a bad one is reported and
//! the shipped table used.
//!
//! Prints the topic searched, each evidence query with its time, then the
//! matches grouped Strong, Likely, Mentioned (at most `--per-group` each,
//! default 20) with their reasons and lines. `--repeat N` runs the query N
//! times and prints the median and max of each evidence query and of the
//! whole. `--list` prints the topics of the table.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use atlas_graph::Store;
use atlas_graph::search::NameIndex;
use atlas_graph::topic::{Strength, TopicOptions};

fn usage() -> ExitCode {
    eprintln!(
        "usage: search_topic <folder> [--store FILE] [--limit N] [--per-group N] \
         [--repeat N] [--list] [<words...>]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut folder: Option<PathBuf> = None;
    let mut store_path: Option<PathBuf> = None;
    let mut opts = TopicOptions::default();
    let mut per_group = 20usize;
    let mut repeat = 1usize;
    let mut list = false;
    let mut words: Vec<String> = Vec::new();
    while let Some(a) = args.next() {
        let num = |v: Option<String>| v.and_then(|v| v.parse::<usize>().ok());
        match a.as_str() {
            "--store" => match args.next() {
                Some(v) => store_path = Some(v.into()),
                None => return usage(),
            },
            "--limit" => match num(args.next()) {
                Some(n) => opts.limit = n,
                None => return usage(),
            },
            "--per-group" => match num(args.next()) {
                Some(n) => per_group = n,
                None => return usage(),
            },
            "--repeat" => match num(args.next()) {
                Some(n) if n > 0 => repeat = n,
                _ => return usage(),
            },
            "--list" => list = true,
            _ if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => words.push(a),
        }
    }
    let Some(folder) = folder.and_then(|f| f.canonicalize().ok()) else {
        return usage();
    };
    let loaded = atlas_index::topic::load_table(&folder);
    if let Some(e) = &loaded.error {
        println!("project topics not used: {e}");
    } else if loaded.project {
        println!("project topics: {}", atlas_index::topic::PROJECT_FILE);
    }
    if list {
        for (t, src) in &loaded.table.topics {
            println!(
                "{:<14} {:<26} {:?}  aliases: {}",
                t.id,
                t.title,
                src,
                t.aliases.join(", ")
            );
        }
        return ExitCode::SUCCESS;
    }
    if words.is_empty() {
        return usage();
    }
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
    let t = Instant::now();
    let names = match NameIndex::from_store(&store) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("name index: {e}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "name index: {} entries, built in {:.1} ms (held by the app; not part of a query)",
        names.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    let text = words.join(" ");
    let mut totals = Vec::new();
    let mut per_source: Vec<(String, Vec<f64>)> = Vec::new();
    let mut last = None;
    for _ in 0..repeat {
        let t = Instant::now();
        let r = atlas_index::topic::search(&store, &folder, &names, &loaded.table, &text, opts);
        totals.push(t.elapsed().as_secs_f64() * 1e3);
        match r {
            Ok(Some(r)) => {
                for s in &r.sources {
                    let name = s.source.name().to_owned();
                    let ms = s.ms.unwrap_or(0.0);
                    match per_source.iter_mut().find(|x| x.0 == name) {
                        Some(x) => x.1.push(ms),
                        None => per_source.push((name, vec![ms])),
                    }
                }
                last = Some(r);
            }
            Ok(None) => {
                println!("nothing to search in {text:?}");
                return ExitCode::SUCCESS;
            }
            Err(e) => {
                eprintln!("query failed: {e}");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(r) = last else {
        return ExitCode::FAILURE;
    };
    if r.fallback {
        println!(
            "{text:?} is not a topic: searched its own words {:?}",
            r.topic.words
        );
    } else {
        println!("topic {} ({})", r.topic.id, r.topic.title);
    }
    let stat = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    for s in &r.sources {
        let times = per_source
            .iter()
            .find(|x| x.0 == s.source.name())
            .map(|x| stat(x.1.clone()))
            .unwrap_or((0.0, 0.0));
        println!(
            "  {:<8} {:>9.2} ms (max {:>8.2})  {:>7} reasons{}{}{}",
            s.source.name(),
            times.0,
            times.1,
            s.found,
            if s.available { "" } else { "  UNAVAILABLE" },
            if s.truncated { "  (capped)" } else { "" },
            if s.note.is_empty() {
                String::new()
            } else {
                format!("  {}", s.note)
            }
        );
    }
    let (med, max) = stat(totals);
    println!(
        "  whole    {med:>9.2} ms (max {max:>8.2}) over {repeat} run(s); matches: {} strong, {} likely, {} mentioned",
        r.counts[0], r.counts[1], r.counts[2]
    );
    for g in Strength::ALL {
        let rows: Vec<_> = r.matches.iter().filter(|m| m.strength == g).collect();
        if rows.is_empty() {
            continue;
        }
        println!(
            "{} ({} of {}):",
            g.name(),
            rows.len().min(per_group),
            r.counts[g as usize]
        );
        for m in rows.into_iter().take(per_group) {
            let reasons: Vec<String> = m
                .reasons
                .iter()
                .map(|x| {
                    let mut s = x.evidence.describe();
                    if let Some(l) = x.line {
                        s.push_str(&format!(" :{l}"));
                    }
                    if x.count > 1 {
                        s.push_str(&format!(" (x{})", x.count));
                    }
                    s
                })
                .collect();
            let more = if m.more_reasons > 0 {
                format!("; +{} more", m.more_reasons)
            } else {
                String::new()
            };
            println!(
                "  {:>6.2}  {}  [{}{more}]",
                m.score,
                m.path,
                reasons.join("; ")
            );
        }
    }
    ExitCode::SUCCESS
}
