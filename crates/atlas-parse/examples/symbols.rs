//! Print the symbol outline, imports and references of one file, or
//! extraction totals for a folder (with references per kind and per file).
//!
//! `cargo run --release -p atlas-parse --example symbols -- <file-or-folder> [--threads N] [--no-refs]`
//!
//! `--no-refs` extracts symbols only, to time extraction without references.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use atlas_core::{Lang, RefKind};
use atlas_parse::{
    FileParse, Queries, ThreadCtx, extract_file, parse_each, parse_each_refs, resolve_threads,
};
use atlas_walk::{WalkOptions, walk};

fn main() {
    quiet_on_closed_pipe();
    let mut args = std::env::args().skip(1);
    let mut path: Option<PathBuf> = None;
    let mut threads = 0usize;
    let mut refs = true;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--threads" => match args.next().and_then(|t| t.parse::<usize>().ok()) {
                Some(n) if n >= 1 => threads = n,
                Some(_) => usage("--threads must be at least 1"),
                None => usage("--threads needs a number"),
            },
            "--no-refs" => refs = false,
            f if f.starts_with("--") => usage(&format!("unknown flag {f}")),
            _ if path.is_none() => path = Some(PathBuf::from(a)),
            _ => usage(&format!("unexpected argument {a}")),
        }
    }
    let Some(path) = path else {
        usage("missing file or folder")
    };
    if let Err(e) = resolve_threads(threads) {
        fail(&e);
    }
    if !path.exists() {
        fail(&format!("{} does not exist", path.display()));
    }
    let queries = Queries::new().expect("queries compile");
    if path.is_dir() {
        folder(&path, threads, &queries, refs);
    } else {
        file(&path, &queries, refs);
    }
}

/// A clear error and exit code 2, as for bad usage, instead of a panic.
fn fail(msg: &str) -> ! {
    eprintln!("symbols: {msg}");
    std::process::exit(2);
}

fn usage(msg: &str) -> ! {
    eprintln!("symbols: {msg}\nusage: symbols <file-or-folder> [--threads N] [--no-refs]");
    std::process::exit(2);
}

fn file(path: &Path, queries: &Queries, refs: bool) {
    let lang = Lang::from_path(path);
    let bytes = std::fs::read(path)
        .unwrap_or_else(|e| fail(&format!("cannot read {}: {e}", path.display())));
    let mut ctx = ThreadCtx::new(queries);
    ctx.refs = refs;
    let fp = extract_file(&mut ctx, lang, &bytes);
    println!(
        "{} ({lang:?}): {} symbols, errors {}, timed out {}, too deep {}, test marker {}",
        path.display(),
        fp.symbols.len(),
        fp.outcome.error_nodes,
        fp.outcome.timed_out,
        fp.outcome.too_deep,
        fp.has_test_marker
    );
    for s in &fp.symbols {
        let depth = std::iter::successors(s.parent, |&p| fp.symbols[p as usize].parent).count();
        let sig = String::from_utf8_lossy(&bytes[s.sig.0 as usize..s.sig.1 as usize]);
        let sig = sig.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut flags = String::new();
        if s.exported {
            flags.push_str(" pub");
        }
        if s.test {
            flags.push_str(" test");
        }
        if let Some(d) = s.doc {
            flags.push_str(&format!(" doc {}-{}", d.lines.0, d.lines.1));
        }
        if s.ordinal > 0 {
            flags.push_str(&format!(" #{}", s.ordinal));
        }
        println!(
            "{:5}-{:<5} {}{:?} {}{flags}  | {sig}",
            s.start_line,
            s.end_line,
            "  ".repeat(depth),
            s.kind,
            s.qualified
        );
    }
    if !refs {
        return;
    }
    let scope =
        |s: Option<u32>| s.map_or("-".to_owned(), |i| fp.symbols[i as usize].qualified.clone());
    println!(
        "{} imports, {} references, {} macro invocations (arguments read as written)",
        fp.refs.imports.len(),
        fp.refs.refs.len(),
        fp.macro_invocations
    );
    for i in &fp.refs.imports {
        let names: Vec<String> = i
            .names
            .iter()
            .map(|n| match &n.alias {
                Some(a) => format!("{} as {a}", n.name),
                None => n.name.clone(),
            })
            .collect();
        println!(
            "{:5}       import {:?} {} {{{}}}  in {}",
            i.line,
            i.form,
            i.module,
            names.join(", "),
            scope(i.scope)
        );
    }
    for r in &fp.refs.refs {
        println!(
            "{:5}:{:<5} {:?} {}{}{}  in {}",
            r.line,
            r.col,
            r.kind,
            r.qualifier,
            if r.qualifier.is_empty() { "" } else { " :: " },
            r.name,
            scope(r.scope)
        );
    }
}

fn folder(root: &Path, threads: usize, queries: &Queries, refs: bool) {
    let listing = walk(&WalkOptions::new(root)).files;
    let results: Mutex<Vec<Option<FileParse>>> = Mutex::new(vec![None; listing.len()]);
    let started = Instant::now();
    let sink = |i: usize, fp: FileParse| {
        results.lock().expect("no poisoning")[i] = Some(fp);
    };
    let stats = if refs {
        parse_each_refs(&listing, root, threads, queries, &sink)
    } else {
        parse_each(&listing, root, threads, queries, &sink)
    }
    .unwrap_or_else(|e| fail(&e));
    let secs = started.elapsed().as_secs_f64();
    let results = results.into_inner().expect("no poisoning");
    let extracted: Vec<_> = results
        .iter()
        .zip(&listing)
        .filter(|(r, f)| r.is_some() && queries.extracts(f.lang))
        .collect();
    let symbols: usize = extracted
        .iter()
        .map(|(r, _)| r.as_ref().map_or(0, |r| r.symbols.len()))
        .sum();
    let markers = extracted
        .iter()
        .filter(|(r, _)| r.as_ref().is_some_and(|r| r.has_test_marker))
        .count();
    let too_deep = results
        .iter()
        .flatten()
        .filter(|r| r.outcome.too_deep)
        .count();
    println!(
        "{}: {} files listed, {} parsed, {} with symbol records, {symbols} symbols, \
         {} timeouts, {too_deep} too deep, {} with errors, {markers} with a test marker, {} threads, {secs:.2} s",
        root.display(),
        listing.len(),
        stats.files_parsed,
        extracted.len(),
        stats.timeouts,
        stats.files_with_errors,
        stats.threads
    );
    if !refs {
        return;
    }
    let with_refs: Vec<&FileParse> = results
        .iter()
        .zip(&listing)
        .filter(|(_, f)| queries.extracts_refs(f.lang))
        .filter_map(|(r, _)| r.as_ref())
        .collect();
    let mut per_file: Vec<usize> = with_refs.iter().map(|r| r.refs.refs.len()).collect();
    per_file.sort_unstable();
    let pick = |q: f64| {
        per_file
            .get(((per_file.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(0)
    };
    let kinds: Vec<String> = RefKind::ALL
        .iter()
        .map(|k| {
            let n: usize = with_refs
                .iter()
                .map(|r| r.refs.refs.iter().filter(|x| x.kind == *k).count())
                .sum();
            format!("{k:?} {n}")
        })
        .collect();
    let imports: usize = with_refs.iter().map(|r| r.refs.imports.len()).sum();
    let macros: u64 = with_refs
        .iter()
        .map(|r| u64::from(r.macro_invocations))
        .sum();
    println!(
        "references: {} files with a references query, {imports} imports, {}, \
         {macros} macro invocations (arguments read as written); per file median {}, p99 {}, max {}",
        with_refs.len(),
        kinds.join(", "),
        pick(0.5),
        pick(0.99),
        per_file.last().copied().unwrap_or(0)
    );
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
        if msg.starts_with("failed printing to stdout") {
            std::process::exit(141);
        }
        default(info);
    }));
}
