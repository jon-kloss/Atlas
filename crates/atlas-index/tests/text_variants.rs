//! Measurement only (story #315): the same words in other FTS5 layouts that
//! are not built, so their cost can be weighed. For each repository under
//! `$ATLAS_TEST_REPOS` named in `ATLAS_TEXT_REPOS` (default tokio,django),
//! the words of every parsed file go into a fresh table per layout:
//!
//! - `dense`: the shipped layout (contentless, `detail=column`, rowids 1..N);
//! - `random`: rowids random 64-bit numbers, as node ids are;
//! - `no-string`: without the `string` column;
//! - `none`: `detail=none`;
//! - `full`: `detail=full`, where FTS5's own `bm25()` works;
//! - `porter`: `tokenize='porter unicode61'` (English stemming).
//!
//! Prints the shadow tables' bytes (after `optimize`), the build time, for
//! `full` the bm25 query time over `ATLAS_TEXT_QUERIES` (a file of one query
//! per line), and match counts of a few word pairs for `dense` and `porter`.

use std::path::PathBuf;
use std::time::Instant;

use atlas_graph::Store;
use atlas_parse::{Queries, ThreadCtx, extract_file};
use atlas_walk::{WalkOptions, walk};
use rayon::prelude::*;

type Row = (String, String, String);

fn words(root: &std::path::Path) -> Vec<Row> {
    let q = Queries::new().unwrap();
    let files: Vec<_> = walk(&WalkOptions::new(root))
        .files
        .into_iter()
        .filter(|f| f.parse && !f.is_symlink && q.languages().any(|l| l == f.lang))
        .collect();
    let per: Vec<Vec<Row>> = files
        .par_iter()
        .map_init(
            || {
                let mut c = ThreadCtx::new(&q);
                c.text = true;
                c
            },
            |ctx, f| {
                let Ok(b) = std::fs::read(root.join(&f.rel_path)) else {
                    return Vec::new();
                };
                extract_file(ctx, f.lang, &b)
                    .text
                    .rows
                    .into_iter()
                    .map(|r| (r.ident, r.comment, r.string))
                    .collect()
            },
        )
        .collect();
    per.into_iter().flatten().collect()
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn quoted(q: &str) -> String {
    let w: Vec<String> = atlas_core::text::tokens(q)
        .map(|t| format!("\"{}\"", t.to_lowercase()))
        .collect();
    w.join(" AND ")
}

#[test]
#[ignore = "needs the test repositories; measurement only"]
fn text_layout_variants() {
    let base = PathBuf::from(std::env::var("ATLAS_TEST_REPOS").expect("ATLAS_TEST_REPOS"));
    let repos = std::env::var("ATLAS_TEXT_REPOS").unwrap_or("tokio,django".into());
    let queries: Vec<String> = std::env::var("ATLAS_TEXT_QUERIES")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| {
            t.lines()
                .map(|l| l.trim().replace('"', ""))
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let tmp = tempfile::tempdir().unwrap();
    for name in repos.split(',') {
        let root = base.join(name);
        let rows = words(&root);
        let source: u64 = walk(&WalkOptions::new(&root))
            .files
            .iter()
            .map(|f| f.size)
            .sum();
        println!(
            "{name}: {} rows, {:.1} MB source",
            rows.len(),
            source as f64 / 1e6
        );
        let variants: [(&str, &str, bool, bool); 6] = [
            (
                "dense",
                "ident, comment, string, content='', contentless_delete=1, detail=column",
                false,
                true,
            ),
            (
                "random",
                "ident, comment, string, content='', contentless_delete=1, detail=column",
                true,
                true,
            ),
            (
                "no-string",
                "ident, comment, content='', contentless_delete=1, detail=column",
                false,
                false,
            ),
            (
                "none",
                "ident, comment, string, content='', contentless_delete=1, detail=none",
                false,
                true,
            ),
            (
                "full",
                "ident, comment, string, content='', contentless_delete=1, detail=full",
                false,
                true,
            ),
            (
                "porter",
                "ident, comment, string, content='', contentless_delete=1, detail=column, tokenize='porter unicode61'",
                false,
                true,
            ),
        ];
        for (label, cols, random, string) in variants {
            let db = tmp.path().join(format!("{name}-{label}.sqlite"));
            let store = Store::create(&db).unwrap();
            let c = store.raw_connection();
            c.execute_batch(&format!("CREATE VIRTUAL TABLE v USING fts5({cols});"))
                .unwrap();
            let t = Instant::now();
            c.execute_batch("BEGIN").unwrap();
            {
                let mut ins3 = c
                    .prepare(
                        "INSERT INTO v (rowid, ident, comment, string) VALUES (?1, ?2, ?3, ?4)",
                    )
                    .ok();
                let mut ins2 = c
                    .prepare("INSERT INTO v (rowid, ident, comment) VALUES (?1, ?2, ?3)")
                    .unwrap();
                for (i, (a, b, s)) in rows.iter().enumerate() {
                    let id = if random {
                        mix(i as u64) as i64
                    } else {
                        i as i64 + 1
                    };
                    match (string, ins3.as_mut()) {
                        (true, Some(st)) => st.execute((id, a, b, s)).unwrap(),
                        _ => ins2.execute((id, a, b)).unwrap(),
                    };
                }
            }
            c.execute_batch("COMMIT; INSERT INTO v (v) VALUES ('optimize');")
                .unwrap();
            let build = t.elapsed().as_secs_f64() * 1e3;
            let bytes: i64 = c
                .query_row(
                    "SELECT sum(pgsize) FROM dbstat WHERE name = 'v' OR name LIKE 'v\\_%' ESCAPE '\\'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let mut line = format!(
                "  {label:<10} {:>11} B {:>6.2}% of source, build {build:.0} ms",
                bytes,
                bytes as f64 * 100.0 / source as f64
            );
            if label == "full" && !queries.is_empty() {
                let mut st = c
                    .prepare(
                        "SELECT rowid, bm25(v, 4.0, 1.0, 1.0) AS s FROM v WHERE v MATCH ?1 \
                         ORDER BY s LIMIT 20",
                    )
                    .unwrap();
                let mut times = Vec::new();
                for q in &queries {
                    let e = quoted(q);
                    let t = Instant::now();
                    let n = st
                        .query_map([e.as_str()], |r| r.get::<_, i64>(0))
                        .unwrap()
                        .count();
                    times.push(t.elapsed().as_secs_f64() * 1e3);
                    let _ = n;
                }
                times.sort_by(f64::total_cmp);
                let at = |p: f64| times[((times.len() - 1) as f64 * p).round() as usize];
                line += &format!(
                    "; bm25 top 20 over {} queries: median {:.2} ms, p95 {:.2} ms, max {:.2} ms",
                    times.len(),
                    at(0.5),
                    at(0.95),
                    at(1.0)
                );
            }
            if label == "dense" || label == "porter" {
                let count = |w: &str| -> i64 {
                    c.query_row(
                        "SELECT count(*) FROM v WHERE v MATCH ?1",
                        [quoted(w)],
                        |r| r.get(0),
                    )
                    .unwrap()
                };
                let pairs: Vec<String> = [
                    "database",
                    "databases",
                    "connect",
                    "connection",
                    "connecting",
                    "query",
                    "queries",
                    "allocate",
                    "allocation",
                ]
                .iter()
                .map(|w| format!("{w} {}", count(w)))
                .collect();
                line += &format!("; rows matching: {}", pairs.join(", "));
            }
            println!("{line}");
        }
    }
}
