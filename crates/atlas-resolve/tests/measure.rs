//! Table build time, bytes per symbol and resolve throughput on a synthetic
//! input of 1,000,000 symbols. Run with
//! `cargo test --release -p atlas-resolve --test measure -- --ignored --nocapture`.

use std::time::Instant;

use atlas_core::{
    FileRefs, Lang, NodeFlags, NodeId, NodeKind, RefKind, Reference, RepoPath, SymbolKind,
};
use atlas_resolve::core::{
    FileInput, PreparedSet, Registry, Repo, SymbolIn, SymbolTable, resolve_files, total_stats,
};

const FILES: usize = 100_000;
const SYMS_PER_FILE: usize = 10;
const REFS_PER_FILE: usize = 20;
/// Distinct names: most are rare, a few (`get`, `new`) are everywhere.
const NAMES: usize = 400_000;

fn xorshift(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// A skewed name index: half the picks from the first 64 names.
fn pick(s: &mut u64) -> usize {
    let r = xorshift(s);
    if r & 1 == 0 {
        (r >> 1) as usize % 64
    } else {
        (r >> 1) as usize % NAMES
    }
}

#[test]
#[ignore]
fn table_and_throughput_at_one_million_symbols() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let names: Vec<String> = (0..NAMES).map(|i| format!("name_{i}")).collect();
    let paths: Vec<RepoPath> = (0..FILES)
        .map(|i| RepoPath::from_bytes(format!("d{}/f{i}.rs", i % 1000).into_bytes()).unwrap())
        .collect();
    let mut symbols: Vec<Vec<SymbolIn>> = Vec::with_capacity(FILES);
    let mut refs: Vec<FileRefs> = Vec::with_capacity(FILES);
    for p in &paths {
        let syms = (0..SYMS_PER_FILE)
            .map(|k| {
                let n = &names[pick(&mut seed)];
                SymbolIn {
                    id: NodeId::derive(p, n, NodeKind::Symbol),
                    name: n.clone(),
                    qualified: n.clone(),
                    kind: if k % 4 == 0 {
                        SymbolKind::Struct
                    } else {
                        SymbolKind::Function
                    },
                    parent: None,
                    exported: k % 2 == 0,
                    start_line: k as u32 * 10 + 1,
                    end_line: k as u32 * 10 + 9,
                }
            })
            .collect();
        symbols.push(syms);
        let rs = (0..REFS_PER_FILE)
            .map(|k| Reference {
                kind: if k % 5 == 0 {
                    RefKind::TypeUse
                } else {
                    RefKind::Call
                },
                name: names[pick(&mut seed)].clone(),
                qualifier: String::new(),
                scope: Some((k % SYMS_PER_FILE) as u32),
                line: k as u32 + 1,
                col: 0,
            })
            .collect();
        refs.push(FileRefs {
            imports: Vec::new(),
            refs: rs,
            bindings: Vec::new(),
        });
    }
    let inputs: Vec<FileInput> = (0..FILES)
        .map(|i| FileInput {
            file: NodeId::derive(&paths[i], "", NodeKind::File),
            path: &paths[i],
            lang: Lang::Rust,
            unit: None,
            flags: NodeFlags::EMPTY,
            symbols: &symbols[i],
            refs: &refs[i],
        })
        .collect();
    let repo = Repo::new(inputs, Vec::new()).unwrap();

    let t = Instant::now();
    let table = SymbolTable::build(&repo);
    let build = t.elapsed();
    let n = FILES * SYMS_PER_FILE;
    println!(
        "table: {n} symbols, {} definitions, {} names, build {:.0} ms, {} bytes, {:.1} bytes per symbol",
        table.len(),
        table.names(),
        build.as_secs_f64() * 1e3,
        table.heap_bytes(),
        table.heap_bytes() as f64 / n as f64
    );
    let _ = Registry::baseline();
    let prepared = PreparedSet::empty();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    for th in [1, threads] {
        let t = Instant::now();
        let out = resolve_files(&repo, &table, &prepared, th);
        let secs = t.elapsed().as_secs_f64();
        let st = total_stats(&out).ref_totals();
        let edges: usize = out.iter().map(|f| f.edges.len()).sum();
        println!(
            "resolve (fallbacks) on {th} threads: {} refs in {:.0} ms, {:.0} refs/s; edges {edges}, resolved {}, likely {}, possible {}, unresolved {}, capped {}",
            st.seen,
            secs * 1e3,
            st.seen as f64 / secs,
            st.at(atlas_core::Confidence::Resolved),
            st.at(atlas_core::Confidence::Likely),
            st.at(atlas_core::Confidence::Possible),
            st.unresolved,
            st.capped
        );
    }
}
