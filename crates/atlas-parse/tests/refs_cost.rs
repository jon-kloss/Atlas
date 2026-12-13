//! What references cost on the pinned checkouts of tokio and ripgrep
//! (`atlas-testrepos fetch tokio ripgrep`, from `$ATLAS_TEST_REPOS`):
//! extraction time with and without references on one thread (best of five,
//! files read first), parse cache bytes with and without references, and
//! references per file (median, p99, max).

use std::path::PathBuf;
use std::time::Instant;

use atlas_core::Lang;
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};
use atlas_walk::{WalkOptions, walk};

#[test]
#[ignore = "needs the test repositories"]
fn refs_cost_on_test_repos() {
    cost(&["tokio", "ripgrep"], &[Lang::Rust]);
}

/// The same for TypeScript, TSX and JavaScript on excalidraw, and Python on
/// django (`atlas-testrepos fetch excalidraw django`).
#[test]
#[ignore = "needs the test repositories"]
fn refs_cost_on_excalidraw_and_django() {
    cost(
        &["excalidraw"],
        &[Lang::TypeScript, Lang::Tsx, Lang::JavaScript],
    );
    cost(&["django"], &[Lang::Python]);
}

fn cost(names: &[&str], langs: &[Lang]) {
    let base = PathBuf::from(std::env::var("ATLAS_TEST_REPOS").expect("ATLAS_TEST_REPOS"));
    let q = Queries::new().unwrap();
    for &name in names {
        let root = base.join(name);
        let files: Vec<(Lang, Vec<u8>)> = walk(&WalkOptions::new(&root))
            .files
            .iter()
            .filter(|f| f.parse && !f.is_symlink && q.extracts(f.lang))
            .filter_map(|f| Some((f.lang, std::fs::read(root.join(&f.rel_path)).ok()?)))
            .collect();
        let run = |refs: bool| -> (f64, Vec<FileParse>) {
            let mut best = f64::MAX;
            let mut out = Vec::new();
            for _ in 0..5 {
                let mut ctx = ThreadCtx::new(&q);
                ctx.refs = refs;
                let t = Instant::now();
                out = files
                    .iter()
                    .map(|(l, b)| extract_file(&mut ctx, *l, b))
                    .collect();
                best = best.min(t.elapsed().as_secs_f64() * 1e3);
            }
            (best, out)
        };
        let (off_ms, off) = run(false);
        let (on_ms, on) = run(true);
        // Symbols do not change with references on.
        for (a, b) in off.iter().zip(&on) {
            assert_eq!(a.symbols, b.symbols);
        }
        let bytes = |v: &[FileParse]| -> usize {
            v.iter()
                .map(|f| {
                    let mut b = Vec::new();
                    f.encode(&mut b);
                    b.len()
                })
                .sum()
        };
        let (cache_off, cache_on) = (bytes(&off), bytes(&on));
        let ours: Vec<&FileParse> = on
            .iter()
            .zip(&files)
            .filter(|(_, (l, _))| langs.contains(l))
            .map(|(f, _)| f)
            .collect();
        let mut per_file: Vec<usize> = ours.iter().map(|f| f.refs.refs.len()).collect();
        per_file.sort_unstable();
        if per_file.is_empty() {
            println!("{name}: no files of the languages");
            continue;
        }
        let at = |p: f64| per_file[((per_file.len() - 1) as f64 * p).round() as usize];
        let refs: usize = per_file.iter().sum();
        let imports: usize = ours.iter().map(|f| f.refs.imports.len()).sum();
        let macros: u64 = ours.iter().map(|f| u64::from(f.macro_invocations)).sum();
        let source: usize = files.iter().map(|(_, b)| b.len()).sum();
        println!(
            "{name}: {} files ({} of {langs:?}), {:.1} MB source; extract without refs {off_ms:.0} ms, \
             with refs {on_ms:.0} ms (+{:.0}%); cache {cache_off} B without refs \
             ({:.1}% of source), {cache_on} B with (+{:.0}%, {:.1}% of source); \
             {imports} imports, {refs} references, {macros} macro invocations (arguments read as written); \
             references per file of those languages median {}, p99 {}, max {}",
            files.len(),
            ours.len(),
            source as f64 / 1e6,
            (on_ms / off_ms - 1.0) * 100.0,
            cache_off as f64 * 100.0 / source as f64,
            (cache_on as f64 / cache_off as f64 - 1.0) * 100.0,
            cache_on as f64 * 100.0 / source as f64,
            at(0.5),
            at(0.99),
            per_file.last().copied().unwrap_or(0),
        );
    }
}
