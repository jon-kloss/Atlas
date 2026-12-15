//! Issue #553: files that are not code (random bytes, one very long line,
//! a file of only openers) must stop at the per-file limit, in every stage
//! of `parse_file` and `extract_file`. The inputs are generated here from a
//! seed and never committed.

use std::time::{Duration, Instant};

use atlas_core::Lang;
use atlas_parse::{ParseProblem, Queries, ThreadCtx, extract_file, parse_file};

/// The limit the tests set. Long enough that the parse, not the clock
/// granularity, is what runs into it.
const LIMIT: Duration = Duration::from_millis(300);

/// Largest time allowed for one file, limit included. Generous for slow
/// debug runners: a release build on a 4 vCPU Xeon stops within 10 ms of
/// the limit on the 1 MB inputs and within 60 ms on 22 MB of one line.
const BOUND: Duration = Duration::from_secs(5);

/// `n` bytes from a fixed-seed SplitMix64 stream.
fn random_bytes(seed: u64, n: usize) -> Vec<u8> {
    let mut state = seed;
    let mut out = Vec::with_capacity(n + 8);
    while out.len() < n {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        out.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
    }
    out.truncate(n);
    out
}

/// The inputs of #553: a language and the bytes given to it.
fn inputs() -> Vec<(&'static str, Lang, Vec<u8>)> {
    let binary = random_bytes(1, 1 << 20);
    let mut v: Vec<(&'static str, Lang, Vec<u8>)> = [
        ("binary.js", Lang::JavaScript),
        ("binary.c", Lang::C),
        ("binary.ts", Lang::TypeScript),
        ("binary.py", Lang::Python),
        ("binary.rs", Lang::Rust),
    ]
    .into_iter()
    .map(|(name, lang)| (name, lang, binary.clone()))
    .collect();
    // 2 MB, the walk's default parse size limit, as one line.
    v.push((
        "longline.js",
        Lang::JavaScript,
        b"var x = 1; ".repeat(2 * 1024 * 1024 / 11),
    ));
    v.push(("openers.rs", Lang::Rust, vec![b'"'; 1 << 20]));
    // Parses well inside 5 s in release, then the references, words and
    // line counts walk a million template strings.
    v.push(("ticks.js", Lang::JavaScript, vec![b'`'; 2 << 20]));
    v
}

fn ctx(q: &Queries) -> ThreadCtx<'_> {
    let mut ctx = ThreadCtx::new(q);
    ctx.timeout = LIMIT;
    ctx.refs = true;
    ctx.text = true;
    ctx
}

#[test]
fn binary_and_long_line_files_stop_at_the_limit_in_extract_file() {
    let q = Queries::new().unwrap();
    let mut ctx = ctx(&q);
    for (name, lang, bytes) in inputs() {
        let started = Instant::now();
        let f = extract_file(&mut ctx, lang, &bytes);
        let took = started.elapsed();
        assert!(
            took < BOUND,
            "{name}: took {took:?}, the limit was {LIMIT:?}"
        );
        assert!(f.outcome.parsed, "{name}: {:?}", f.outcome);
        if f.outcome.timed_out {
            assert_eq!(f.problem, Some(ParseProblem::TimedOut), "{name}");
            // Symbols survive a limit reached after they were built; the
            // references and words never do.
            assert!(f.text.rows.is_empty(), "{name}");
            assert!(
                f.refs.refs.is_empty() && f.refs.imports.is_empty(),
                "{name}"
            );
            assert!(!f.cacheable(), "{name}");
        } else {
            // Finished in time: then it finished before the limit, not
            // long after it with syntax errors.
            assert!(took < LIMIT + BOUND / 2, "{name}: took {took:?}");
        }
    }
}

#[test]
fn binary_and_long_line_files_stop_at_the_limit_in_parse_file() {
    let q = Queries::new().unwrap();
    let mut ctx = ctx(&q);
    for (name, lang, bytes) in inputs() {
        let started = Instant::now();
        let out = parse_file(&mut ctx, lang, &bytes);
        let took = started.elapsed();
        assert!(
            took < BOUND,
            "{name}: took {took:?}, the limit was {LIMIT:?}"
        );
        assert!(out.parsed, "{name}: {out:?}");
        if out.timed_out {
            assert_eq!(out.symbols, 0, "{name}");
        }
    }
    // The context is reusable afterwards.
    ctx.timeout = atlas_parse::DEFAULT_TIMEOUT;
    let out = parse_file(&mut ctx, Lang::C, b"int f(void){return 0;}");
    assert!(!out.timed_out && out.symbols == 1, "{out:?}");
}

#[test]
fn seeded_bytes_are_stable() {
    let a = random_bytes(1, 64);
    assert_eq!(a, random_bytes(1, 64));
    assert_ne!(a, random_bytes(2, 64));
    assert_eq!(random_bytes(1, 1 << 20).len(), 1 << 20);
}

/// Release measurement for the pull request of #553: time of
/// `extract_file` (references and text on) and `parse_file` per input at the
/// default limit and at 300 ms.
///
/// `cargo test --release -p atlas-parse --test limits measure_limits -- --ignored --nocapture`
#[test]
#[ignore = "measurement, run by hand in release"]
fn measure_limits() {
    let q = Queries::new().unwrap();
    let mut inputs = inputs();
    // The 22 MB file of the issue, above the walk's parse size limit.
    inputs.push((
        "longline22.js",
        Lang::JavaScript,
        b"var x = 1; ".repeat(2_000_000),
    ));
    println!("| File | Limit | extract_file | Outcome | parse_file | Outcome |");
    println!("| --- | --- | --- | --- | --- | --- |");
    for limit in [Duration::from_millis(300), atlas_parse::DEFAULT_TIMEOUT] {
        for (name, lang, bytes) in &inputs {
            let mut ctx = ctx(&q);
            ctx.timeout = limit;
            let t = Instant::now();
            let f = extract_file(&mut ctx, *lang, bytes);
            let te = t.elapsed();
            let mut ctx = ctx;
            let t = Instant::now();
            let out = parse_file(&mut ctx, *lang, bytes);
            let tp = t.elapsed();
            let fo = match f.problem {
                Some(ParseProblem::TimedOut) => "TimedOut".to_owned(),
                Some(p) => format!("{:?}", p.kind()),
                None => "clean".to_owned(),
            };
            let po = if out.timed_out {
                "TimedOut"
            } else {
                "finished"
            };
            println!(
                "| {name} | {} ms | {} ms | {fo} | {} ms | {po} |",
                limit.as_millis(),
                te.as_millis(),
                tp.as_millis()
            );
        }
    }
}
