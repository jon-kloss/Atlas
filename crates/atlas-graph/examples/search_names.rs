//! Try name search on an index.
//!
//! `cargo run --release -p atlas-graph --example search_names -- <index.sqlite> [<query>] [--limit N]`
//!
//! Prints the build time, size, query time and the best hits with kind,
//! tier, score and path. Ranks are 0 until reach is stored.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use atlas_graph::Store;
use atlas_graph::search::{NameIndex, SearchOpts, search_names};

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut store_path = None;
    let mut query = None;
    let mut limit = 20usize;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--limit" => match args.next().and_then(|v| v.parse().ok()) {
                Some(n) => limit = n,
                None => return usage(),
            },
            _ if store_path.is_none() => store_path = Some(PathBuf::from(a)),
            _ if query.is_none() => query = Some(a),
            _ => return usage(),
        }
    }
    let Some(store_path) = store_path else {
        return usage();
    };
    let query = query.unwrap_or_default();
    let store = match Store::open_read_only(&store_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot open {}: {e}", store_path.display());
            return ExitCode::from(1);
        }
    };
    let t = Instant::now();
    let ix = match NameIndex::from_store(&store) {
        Ok(ix) => ix,
        Err(e) => {
            eprintln!("cannot read the index: {e}");
            return ExitCode::from(1);
        }
    };
    let build = t.elapsed();
    println!(
        "name index: {} entries, built in {:.1} ms, {:.1} MB",
        ix.live(),
        build.as_secs_f64() * 1e3,
        ix.heap_bytes() as f64 / 1e6
    );
    let t = Instant::now();
    let hits = search_names(&ix, &query, limit, SearchOpts::default());
    println!(
        "query {query:?}: {} hits in {:.2} ms (one thread)",
        hits.len(),
        t.elapsed().as_secs_f64() * 1e3
    );
    for h in hits {
        let e = h.entry as usize;
        let name = String::from_utf8_lossy(ix.full_text(e));
        let path = ix
            .path(e)
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .unwrap_or_default();
        println!(
            "{:<6} {:<9} {:>5} {name}  ({path})",
            format!("{:?}", h.kind).to_lowercase(),
            format!("{:?}", h.tier).to_lowercase(),
            h.score,
        );
    }
    ExitCode::SUCCESS
}

fn usage() -> ExitCode {
    eprintln!("usage: search_names <index.sqlite> [<query>] [--limit N]");
    ExitCode::from(2)
}
