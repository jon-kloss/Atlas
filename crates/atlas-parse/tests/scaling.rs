//! Issue #162: extraction must stay near-linear in the number of symbols in
//! one file. Before the fix, 20,000 one-line Rust functions took about 40 s
//! in a release build; the bound here is generous so that a slow debug build
//! on a busy CI runner still passes, while a quadratic step does not.

use std::time::{Duration, Instant};

use atlas_core::Lang;
use atlas_parse::{Queries, ThreadCtx, extract_file};

const N: usize = 20_000;
const BOUND: Duration = Duration::from_secs(15);

fn check(lang: Lang, src: &str, want: usize) {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    // Well above the bound, so a slow run fails on the bound below with its
    // time, not as an empty timed-out result.
    ctx.timeout = Duration::from_secs(120);
    let started = Instant::now();
    let fp = extract_file(&mut ctx, lang, src.as_bytes());
    let took = started.elapsed();
    assert!(
        fp.outcome.parsed && !fp.outcome.timed_out,
        "{lang:?}: {:?}",
        fp.outcome
    );
    assert_eq!(fp.symbols.len(), want, "{lang:?}");
    assert!(
        took < BOUND,
        "{lang:?}: {want} symbols took {took:?}, bound {BOUND:?}"
    );
}

fn lines(line: &str) -> String {
    let mut s = String::with_capacity(N * (line.len() + 1));
    for _ in 0..N {
        s.push_str(line);
        s.push('\n');
    }
    s
}

#[test]
fn many_rust_functions_at_top_level() {
    check(Lang::Rust, &lines("fn f(){}"), N);
}

#[test]
fn many_rust_functions_in_one_module() {
    // An inline module is a scope, not a symbol.
    let src = format!("mod m {{\n{}}}\n", lines("fn f(){}"));
    check(Lang::Rust, &src, N);
}

#[test]
fn many_rust_methods_in_one_impl() {
    let src = format!("struct S;\nimpl S {{\n{}}}\n", lines("fn f(){}"));
    check(Lang::Rust, &src, N + 1);
}

#[test]
fn many_documented_rust_functions_with_attributes() {
    // Exercises the doc-comment and attribute look-back for every item.
    check(
        Lang::Rust,
        &lines("/// Doc.\n#[inline]\n// note\npub fn f(){}"),
        N,
    );
}

#[test]
fn many_python_functions() {
    check(Lang::Python, &lines("def f(): pass"), N);
}

#[test]
fn many_javascript_functions() {
    check(Lang::JavaScript, &lines("function f(){}"), N);
}

#[test]
fn many_typescript_functions() {
    check(Lang::TypeScript, &lines("function f(){}"), N);
}

#[test]
fn many_rust_test_functions_keep_inner_cfg_test() {
    // The per-container memo must still see `#![cfg(test)]`.
    let src = format!("#![cfg(test)]\n{}", lines("#[test]\nfn f(){}"));
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.timeout = Duration::from_secs(120);
    let fp = extract_file(&mut ctx, Lang::Rust, src.as_bytes());
    assert!(!fp.outcome.timed_out, "{:?}", fp.outcome);
    assert_eq!(fp.symbols.len(), N);
    assert!(fp.symbols.iter().all(|s| s.test));
    assert!(!fp.has_test_marker);
}
