//! Parse problems of one file: syntax errors with their first line, the
//! guards, and the problem of a clean file (none).

use std::time::Duration;

use atlas_core::{Lang, ProblemKind};
use atlas_parse::{
    MAX_ERRORS_COUNTED, MAX_NESTING, ParseProblem, Queries, ThreadCtx, extract_file,
};

fn problem(lang: Lang, src: &str) -> (Option<ParseProblem>, usize) {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, lang, src.as_bytes());
    (fp.problem, fp.symbols.len())
}

#[test]
fn clean_files_have_no_problem() {
    for (lang, src) in [
        (Lang::Rust, "fn a() {}\nstruct S;\n"),
        (Lang::Python, "def a():\n    return 1\n"),
        (Lang::JavaScript, "function a() { return 1 }\n"),
        (Lang::TypeScript, "export class C { m(): void {} }\n"),
        (Lang::C, "int add(int a, int b) { return a + b; }\n"),
        (Lang::Rust, ""),
    ] {
        assert_eq!(problem(lang, src).0, None, "{lang:?}");
    }
}

#[test]
fn first_error_line_is_one_based_and_symbols_survive() {
    let src = "fn one() {}\n\nstruct Two;\n\n// comment\nfn three() {}\nlet x = ;\nfn four() {}\n";
    let (p, symbols) = problem(Lang::Rust, src);
    match p {
        Some(ParseProblem::SyntaxErrors { count, first_line }) => {
            assert_eq!(first_line, 7, "{p:?}");
            assert!(count >= 1);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        symbols >= 3,
        "symbols before and after the error: {symbols}"
    );
}

#[test]
fn syntax_errors_in_every_extracting_language_and_in_c() {
    for (lang, src) in [
        (Lang::Python, "def a():\n    return 1\n\ndef (:\n"),
        (Lang::JavaScript, "function a() {}\nfunction (\n"),
        (Lang::TypeScript, "class C {\n  m(: void {}\n}\n"),
        (Lang::C, "int ok(void) { return 0; }\nint broken( {\n"),
    ] {
        match problem(lang, src).0 {
            Some(ParseProblem::SyntaxErrors { first_line, .. }) => {
                assert!((2..=4).contains(&first_line), "{lang:?}: {first_line}");
            }
            other => panic!("{lang:?}: {other:?}"),
        }
    }
}

#[test]
fn error_count_is_capped_and_bounded() {
    // One error per line, far more than the cap.
    let src = "let x = ;\n".repeat(MAX_ERRORS_COUNTED as usize * 3);
    match problem(Lang::Rust, &src).0 {
        Some(ParseProblem::SyntaxErrors { count, first_line }) => {
            assert!(count <= MAX_ERRORS_COUNTED, "{count}");
            assert_eq!(first_line, 1);
        }
        other => panic!("{other:?}"),
    }
    // Binary noise is one giant error at worst.
    let noise: String = (0..20_000)
        .map(|i| ["}", ")", "@@", "\u{7f}"][i % 4])
        .collect();
    assert!(matches!(
        problem(Lang::Rust, &noise).0,
        Some(ParseProblem::SyntaxErrors { .. })
    ));
}

#[test]
fn guards_report_their_problem() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let deep = format!(
        "x = {}1{};\n",
        "(".repeat(MAX_NESTING + 5),
        ")".repeat(MAX_NESTING + 5)
    );
    let fp = extract_file(&mut ctx, Lang::JavaScript, deep.as_bytes());
    assert_eq!(fp.problem, Some(ParseProblem::TooDeep));

    ctx.timeout = Duration::ZERO;
    let big = "fn f() { let x = 1; }\n".repeat(20_000);
    let fp = extract_file(&mut ctx, Lang::Rust, big.as_bytes());
    assert_eq!(fp.problem, Some(ParseProblem::TimedOut));
    assert!(fp.symbols.is_empty());
    let fp = extract_file(&mut ctx, Lang::C, big.as_bytes());
    assert_eq!(fp.problem, Some(ParseProblem::TimedOut));
}

#[test]
fn problems_map_to_kinds_and_metrics() {
    let cases = [
        (
            ParseProblem::SyntaxErrors {
                count: 3,
                first_line: 9,
            },
            ProblemKind::SyntaxErrors,
            (Some(3.0), Some(9.0)),
        ),
        (
            ParseProblem::TimedOut,
            ProblemKind::TimedOut,
            (Some(-1.0), None),
        ),
        (
            ParseProblem::TooDeep,
            ProblemKind::TooDeep,
            (Some(-2.0), None),
        ),
        (
            ParseProblem::Unreadable,
            ProblemKind::Unreadable,
            (Some(-3.0), None),
        ),
        (
            ParseProblem::TooLarge { bytes: 5 },
            ProblemKind::TooLarge,
            (Some(-4.0), None),
        ),
        (
            ParseProblem::NoGrammar,
            ProblemKind::NoGrammar,
            (None, None),
        ),
    ];
    for (p, k, m) in cases {
        assert_eq!(p.kind(), k);
        assert_eq!(p.metrics(), m);
    }
}

/// A missing token of a hidden rule has no node to point at: the problem is
/// still reported, with the innermost line known (documented limit).
#[test]
fn hidden_missing_token_is_still_reported() {
    let src = "class A:\n    pass\n\n1syntax_error  # NOQA\n";
    match problem(Lang::Python, src).0 {
        Some(ParseProblem::SyntaxErrors { count, first_line }) => {
            assert_eq!(count, 1);
            assert!((1..=4).contains(&first_line));
        }
        other => panic!("{other:?}"),
    }
}

/// Known upstream limit (#254): tree-sitter-typescript 0.23.2, the newest
/// release on crates.io, rejects an import type (`typeof import("...")` or
/// `import("...").T`) as a type argument of a call, though it is valid
/// TypeScript. Atlas does not patch the grammar. This test pins the current
/// behaviour; when a fixed release is adopted it fails, and the assertions
/// flip to `None`.
#[test]
fn known_limit_typeof_import_in_call_type_arguments() {
    for src in [
        "const t = foo<typeof import(\"./a\")>();\n",
        "const t = foo<\n  typeof import(\"./a\")\n>();\n",
        "const t = foo<import(\"./a\").T>();\n",
    ] {
        assert!(
            matches!(
                problem(Lang::TypeScript, src).0,
                Some(ParseProblem::SyntaxErrors { .. })
            ),
            "#254: grammar now accepts it, flip this test: {src}"
        );
    }
    // The same type elsewhere parses cleanly, so the limit is the call form.
    for src in [
        "type T = typeof import(\"./a\");\n",
        "let v: Array<typeof import(\"./a\")>;\n",
        "const t = foo<string>();\n",
    ] {
        assert_eq!(problem(Lang::TypeScript, src).0, None, "{src}");
    }
}
