//! Code line counts (SDD 4.1): comments by syntax tree, the fallback, the
//! invariant, the very-large case and thread independence.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use atlas_core::Lang;
use atlas_parse::{
    LineCounts, Queries, ThreadCtx, VERY_LARGE_LINES, count_lines_unparsed, extract_file,
    parse_each,
};
use atlas_walk::{WalkOptions, walk};

fn counts(lang: Lang, src: &str) -> (u32, u32, u32, u32) {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, lang, src.as_bytes());
    assert!(fp.outcome.parsed, "{:?}", fp.outcome);
    let l = fp.lines;
    assert_eq!(l.total, l.blank + l.comment + l.code);
    (l.total, l.blank, l.comment, l.code)
}

#[test]
fn rust_table() {
    // trailing comment is code; doc comments are comments; block comment of
    // 5 lines with an empty one inside; code after a block comment's end.
    let src = "\
//! crate doc
/// item doc
fn a() {} // trailing
/* open
   text

   more */
fn b() {}
/* c */ fn c() {}

let s = \"// not a comment\";
";
    assert_eq!(counts(Lang::Rust, src), (11, 2, 5, 4));
}

#[test]
fn rust_crlf_no_final_newline_and_empty() {
    assert_eq!(
        counts(Lang::Rust, "fn a() {}\r\n// c\r\n\r\nfn b() {}"),
        (4, 1, 1, 2)
    );
    assert_eq!(counts(Lang::Rust, ""), (0, 0, 0, 0));
    assert_eq!(counts(Lang::Rust, "\n\n"), (2, 2, 0, 0));
    assert_eq!(counts(Lang::Rust, "// only"), (1, 0, 1, 0));
}

#[test]
fn python_docstrings_are_code() {
    let src = "\
# header
def f():
    \"\"\"doc
    string\"\"\"
    x = 1  # trailing

    # inner
    return x
";
    assert_eq!(counts(Lang::Python, src), (8, 1, 2, 5));
}

#[test]
fn js_and_ts_table() {
    let src = "\
// one
/* two
   three */
const a = 1; // four
/**
 * doc
 */
function f() {}

";
    for lang in [Lang::JavaScript, Lang::TypeScript, Lang::Tsx] {
        assert_eq!(counts(lang, src), (9, 1, 6, 2), "{lang:?}");
    }
}

#[test]
fn error_nodes_are_not_comments() {
    // Unclosed brace: error recovery, but the code lines stay code.
    let (total, _, comment, code) = counts(Lang::Rust, "fn a( {\nlet x = 1;\n// c\n");
    assert_eq!((total, comment), (3, 1));
    assert_eq!(code, 2);
}

#[test]
fn unparsed_text_code_equals_non_blank_lines() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.toml"), "# c\n\nk = 1\n  \nz").unwrap();
    let w = walk(&WalkOptions::new(dir.path()));
    let scan = w.files[0].scan.as_ref().unwrap();
    let l = count_lines_unparsed(scan);
    assert_eq!(
        l,
        LineCounts {
            total: 5,
            blank: 2,
            comment: 0,
            code: 3
        }
    );
    // A language without grammar through extract_file agrees.
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, Lang::Go, b"# c\n\nk = 1\n  \nz");
    assert_eq!(fp.lines, l);
}

#[test]
fn too_deep_file_falls_back_to_non_blank_lines() {
    let src = format!("{}\n\n// c\n", "{".repeat(3000));
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, Lang::Rust, src.as_bytes());
    assert!(fp.outcome.too_deep);
    assert_eq!((fp.lines.total, fp.lines.comment, fp.lines.code), (3, 0, 2));
}

#[test]
fn sixty_thousand_lines_is_parsed_and_very_large() {
    let src = "fn f() {}\n// c\n".repeat(30_000);
    assert!(src.len() < 2 << 20);
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, Lang::Rust, src.as_bytes());
    assert!(fp.outcome.parsed);
    assert_eq!(fp.symbols.len(), 30_000);
    assert!(fp.lines.total > VERY_LARGE_LINES && fp.lines.very_large());
    assert_eq!((fp.lines.comment, fp.lines.code), (30_000, 30_000));
}

/// Each fixture and the crate's own sources: the invariant, agreement with
/// the walk's scan, and the same answer with 1 and 7 threads.
#[test]
fn invariant_and_thread_independence_over_trees() {
    let roots = [
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
    ];
    for root in roots {
        check_tree(&root);
    }
}

fn check_tree(root: &Path) -> usize {
    let w = walk(&WalkOptions::new(root));
    let q = Queries::new().unwrap();
    let run = |threads| {
        let out = Mutex::new(vec![None; w.files.len()]);
        parse_each(&w.files, root, threads, &q, &|i, fp| {
            out.lock().unwrap()[i] = Some(fp.lines);
        })
        .unwrap();
        out.into_inner().unwrap()
    };
    let one = run(1);
    assert_eq!(one, run(7));
    let mut n = 0;
    for (f, l) in w.files.iter().zip(&one) {
        let Some(l) = l else { continue };
        n += 1;
        assert_eq!(l.total, l.blank + l.comment + l.code, "{:?}", f.rel_path);
        if let Some(s) = &f.scan {
            assert_eq!(l.total, s.total_lines, "{:?}", f.rel_path);
            assert!(
                l.code >= 1 || s.non_blank_lines == l.comment,
                "{:?}",
                f.rel_path
            );
        }
    }
    n
}

/// The pinned checkouts (`atlas-testrepos fetch tokio django excalidraw`),
/// from `$ATLAS_TEST_REPOS`. Also prints extraction time with and without
/// counting on tokio.
#[test]
#[ignore = "needs the test repositories"]
fn test_repos_invariant_and_cost() {
    let base = PathBuf::from(std::env::var("ATLAS_TEST_REPOS").expect("ATLAS_TEST_REPOS"));
    for name in ["tokio", "django", "excalidraw"] {
        let n = check_tree(&base.join(name));
        println!("{name}: {n} files, total = blank + comment + code on all");
    }
    let root = base.join("tokio");
    let w = walk(&WalkOptions::new(&root));
    let q = Queries::new().unwrap();
    let time = |count: bool| {
        let mut best = f64::MAX;
        for _ in 0..5 {
            let mut ctx = ThreadCtx::new(&q);
            ctx.count_lines = count;
            let t = Instant::now();
            for f in w.files.iter().filter(|f| f.parse && !f.is_symlink) {
                if let Ok(b) = std::fs::read(root.join(&f.rel_path)) {
                    std::hint::black_box(extract_file(&mut ctx, f.lang, &b));
                }
            }
            best = best.min(t.elapsed().as_secs_f64() * 1e3);
        }
        best
    };
    let (off, on) = (time(false), time(true));
    println!(
        "tokio single thread, best of 5: without {off:.1} ms, with {on:.1} ms, +{:.1}%",
        (on / off - 1.0) * 100.0
    );
}
