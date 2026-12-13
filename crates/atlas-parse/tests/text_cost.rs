//! What the full-text words cost on the pinned checkouts of tokio and
//! django (`atlas-testrepos fetch tokio django`, from `$ATLAS_TEST_REPOS`),
//! on one thread, best of three, files read first (story #315):
//! extraction time with and without words, the time to get the words on a
//! parse cache hit (parse again with the cached symbols), the parse cache
//! bytes today, and the bytes the words would add to it if they were
//! cached (their text plus a length per column).

use std::path::PathBuf;
use std::time::Instant;

use atlas_core::Lang;
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file, extract_text};
use atlas_walk::{WalkOptions, walk};

#[test]
#[ignore = "needs the test repositories"]
fn text_cost_on_test_repos() {
    let base = PathBuf::from(std::env::var("ATLAS_TEST_REPOS").expect("ATLAS_TEST_REPOS"));
    let q = Queries::new().unwrap();
    for name in ["tokio", "django"] {
        let root = base.join(name);
        let files: Vec<(Lang, Vec<u8>)> = walk(&WalkOptions::new(&root))
            .files
            .iter()
            .filter(|f| f.parse && !f.is_symlink && q.languages().any(|l| l == f.lang))
            .filter_map(|f| Some((f.lang, std::fs::read(root.join(&f.rel_path)).ok()?)))
            .collect();
        let best = |f: &mut dyn FnMut() -> Vec<FileParse>| -> (f64, Vec<FileParse>) {
            let mut best = f64::MAX;
            let mut out = Vec::new();
            for _ in 0..3 {
                let t = Instant::now();
                out = f();
                best = best.min(t.elapsed().as_secs_f64() * 1e3);
            }
            (best, out)
        };
        let run = |text: bool| {
            let mut ctx = ThreadCtx::new(&q);
            ctx.text = text;
            files
                .iter()
                .map(|(l, b)| extract_file(&mut ctx, *l, b))
                .collect()
        };
        let (off_ms, off) = best(&mut || run(false));
        let (on_ms, on) = best(&mut || run(true));
        let (hit_ms, _) = best(&mut || {
            let mut ctx = ThreadCtx::new(&q);
            files
                .iter()
                .zip(&off)
                .map(|((l, b), fp)| FileParse {
                    text: extract_text(&mut ctx, *l, b, &fp.symbols),
                    ..FileParse::default()
                })
                .collect()
        });
        let cache: usize = off
            .iter()
            .map(|f| {
                let mut b = Vec::new();
                f.encode(&mut b);
                b.len()
            })
            .sum();
        let words: usize = on
            .iter()
            .flat_map(|f| &f.text.rows)
            .map(|r| r.ident.len() + r.comment.len() + r.string.len() + 4 * 3 + 4)
            .sum();
        let rows: usize = on.iter().map(|f| f.text.rows.len()).sum();
        let long: u64 = on.iter().map(|f| u64::from(f.text.long_tokens)).sum();
        let cut: u64 = on.iter().map(|f| u64::from(f.text.cut_words)).sum();
        let source: usize = files.iter().map(|(_, b)| b.len()).sum();
        println!(
            "{name}: {} files, {:.1} MB source; extract {off_ms:.0} ms without words, \
             {on_ms:.0} ms with (+{:.0}%); words on a cache hit {hit_ms:.0} ms; \
             parse cache {cache} B ({:.1}% of source); words if cached {words} B \
             (+{:.0}% on the cache, {:.1}% of source); {rows} rows, {long} long tokens \
             dropped, {cut} words cut",
            files.len(),
            source as f64 / 1e6,
            (on_ms / off_ms - 1.0) * 100.0,
            cache as f64 * 100.0 / source as f64,
            words as f64 * 100.0 / cache as f64,
            words as f64 * 100.0 / source as f64,
        );
    }
}
