//! SDD 8.3. Source only: these fixtures are never executed.

use std::fmt::Write;
use std::sync::OnceLock;
use std::time::Duration;

use atlas_core::Lang;
use atlas_parse::edge_cases::{Kind, extract};
use atlas_parse::{ParseProblem, Queries, Span, ThreadCtx, extract_file};

fn context() -> ThreadCtx<'static> {
    static QUERIES: OnceLock<Queries> = OnceLock::new();
    ThreadCtx::new(QUERIES.get_or_init(|| Queries::new().unwrap()))
}

fn quote(source: &str, span: Span) -> &str {
    let (from, to) = span.bytes;
    let text = &source[from as usize..to as usize];
    let line = 1 + source[..from as usize].matches('\n').count() as u32;
    assert_eq!(span.lines, (line, line + text.matches('\n').count() as u32));
    text
}

fn check(lang: Lang, source: &str, expected: &str) {
    let mut ctx = context();
    let bytes = source.as_bytes();
    let file = extract_file(&mut ctx, lang, bytes);
    assert_eq!(file.problem, None, "{lang:?}");
    assert!(!file.outcome.error_nodes);
    let rows = extract(&mut ctx, lang, bytes, &file.symbols).unwrap();
    let again = extract(&mut ctx, lang, bytes, &file.symbols).unwrap();
    assert_eq!(again, rows);

    let mut actual = String::new();
    for row in rows {
        let owner = &file.symbols[row.owner as usize];
        assert!(owner.bytes.0 <= row.span.bytes.0 && row.span.bytes.1 <= owner.bytes.1);
        let line = row.span.lines.0;
        assert_eq!(row.excerpt(source), source.lines().nth(line as usize - 1));
        let evidence = quote(source, row.span);
        write!(actual, "{}:{line} {:?} | {evidence}", owner.name, row.kind).unwrap();
        if let Some(rejected) = row.rejected {
            assert_eq!(row.kind, Kind::Validation);
            assert!(row.span.bytes.0 <= rejected.bytes.0 && rejected.bytes.1 <= row.span.bytes.1);
            write!(actual, " | {}", quote(source, rejected)).unwrap();
        }
        actual.push('\n');
    }
    assert_eq!(actual, expected, "{lang:?}");
}

#[test]
fn nested_functions_and_exits_in_source_order() {
    for lang in [Lang::JavaScript, Lang::TypeScript, Lang::Tsx] {
        check(
            lang,
            include_str!("fixtures/edge_cases/web.js"),
            include_str!("fixtures/edge_cases/web.expected"),
        );
    }
    check(
        Lang::Python,
        include_str!("fixtures/edge_cases/nested.py"),
        include_str!("fixtures/edge_cases/nested.expected"),
    );
    check(
        Lang::Rust,
        include_str!("fixtures/edge_cases/nested.rs.txt"),
        include_str!("fixtures/edge_cases/rust.expected"),
    );
}

#[test]
fn pattern_and_ternary_conditions() {
    check(
        Lang::Rust,
        "fn f(x: Option<i32>) { if let None = x { log(); } }",
        "f:1 Null | let None = x\n",
    );
    check(
        Lang::Python,
        "def f(x): return 1 if x is None else 2",
        "f:1 Null | x is None\n",
    );
    check(
        Lang::Tsx,
        "const A = (x: number) => flags.beta ? <p/> : <b/>;",
        "A:1 FeatureFlag | flags.beta\n",
    );
}

#[test]
fn nested_same_name_uses_the_exact_symbol_on_one_line() {
    let src = b"function f(a) { function f(b) { if (b) return 1; } if (a) return 2; }";
    let mut ctx = context();
    let file = extract_file(&mut ctx, Lang::JavaScript, src);
    assert_eq!(file.problem, None);
    let rows = extract(&mut ctx, Lang::JavaScript, src, &file.symbols).unwrap();
    let actual: Vec<_> = rows.iter().map(|r| (r.owner, r.kind)).collect();
    assert_eq!(
        actual,
        [
            (1, Kind::Guard),
            (1, Kind::EarlyReturn),
            (0, Kind::Guard),
            (0, Kind::EarlyReturn),
        ]
    );
}

#[test]
fn conditional_exit_and_rebindable_names_do_not_establish_rejected_values() {
    check(
        Lang::JavaScript,
        concat!(
            "function f(x, undefined) {\n",
            "  if (x === undefined) throw 1;\n",
            "  if (x === 2) { if (allowed()) return x; throw 2; }\n",
            "  return x;\n",
            "}\n",
        ),
        concat!(
            "f:2 Guard | x === undefined\n",
            "f:2 Validation | x === undefined\n",
            "f:2 Null | x === undefined\n",
            "f:3 SpecialConstant | x === 2\n",
            "f:3 Guard | allowed()\n",
            "f:3 EarlyReturn | return x;\n",
        ),
    );
}

#[test]
fn boolean_rejection_and_logging_before_an_exit() {
    check(
        Lang::JavaScript,
        concat!(
            "function f(x) {\n",
            "  if (x === false) throw 1;\n",
            "  if (x == true) throw 2;\n",
            "  if (invalid(x)) { log(x); throw 3; }\n",
            "  if (x === 4) { log(x); throw 4; }\n",
            "  { return 1; }\n",
            "}\n",
        ),
        concat!(
            "f:2 Guard | x === false\n",
            "f:2 Validation | x === false | false\n",
            "f:2 SpecialConstant | x === false\n",
            "f:3 Guard | x == true\n",
            "f:3 Validation | x == true\n",
            "f:3 SpecialConstant | x == true\n",
            "f:4 Guard | invalid(x)\n",
            "f:4 Validation | invalid(x)\n",
            "f:5 Guard | x === 4\n",
            "f:5 Validation | x === 4\n",
            "f:5 SpecialConstant | x === 4\n",
        ),
    );
}

#[test]
fn ordinary_code_and_lookalikes_are_not_cases() {
    let web = r#"function ordinary(x) {
        // if (x === null) throw new Error();
        const message = "if (x.length === 0) return 42;";
        if (x === other) log(42);
        if (x + 1) validate(x);
        if (featureCount) log(flags.beta);
        if (check(x < 0, x === null, x === "")) log(x);
        const local = () => { if (x < 0) return false; };
        return x; // normal final return
    }"#;
    for lang in [Lang::JavaScript, Lang::TypeScript, Lang::Tsx] {
        check(lang, web, "");
    }
    check(
        Lang::Python,
        "def f(x):\n    if x == f'{x}': log(3)\n    return x  # end\n",
        "",
    );
    check(
        Lang::Rust,
        "fn f(x: i32) -> i32 { if cfg!(test) { log(1); } return x; }",
        "",
    );
}

#[test]
fn multiline_condition_and_exact_crlf_excerpt() {
    check(
        Lang::JavaScript,
        "function f(a) {\r\n  if (a ===\r\n    'ø') throw 1;\r\n}\r\n",
        concat!(
            "f:2 Guard | a ===\r\n    'ø'\n",
            "f:2 Validation | a ===\r\n    'ø' | 'ø'\n",
            "f:2 SpecialConstant | a ===\r\n    'ø'\n",
        ),
    );
}

#[test]
fn excerpt_is_a_bounded_utf8_slice_even_late_on_a_long_line() {
    let pad = "界".repeat(200);
    let src = format!("function f(a) {{ /*{pad}*/ if (a === '{pad}') throw 1; }}");
    let mut ctx = context();
    let lang = Lang::JavaScript;
    let file = extract_file(&mut ctx, lang, src.as_bytes());
    assert_eq!(file.problem, None);
    let rows = extract(&mut ctx, lang, src.as_bytes(), &file.symbols).unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        let excerpt = row.excerpt(&src).unwrap();
        assert!(excerpt.len() <= 240 && excerpt.contains("a ==="));
        assert!(src.contains(excerpt));
        assert_eq!(row.excerpt(""), None);
    }
}

#[test]
fn intact_functions_survive_syntax_errors_but_limits_discard_partial_cases() {
    let mut ctx = context();
    let lang = Lang::JavaScript;
    let src = b"function f(a) { if (a === null) throw 1; }";
    let file = extract_file(&mut ctx, lang, src);
    assert_eq!(file.problem, None);
    let mut broken = src.to_vec();
    broken.extend_from_slice(b"\nfunction bad(x) { if (x) return 1; const y = ; }");
    let recovered = extract_file(&mut ctx, lang, &broken);
    assert!(matches!(
        recovered.problem,
        Some(ParseProblem::SyntaxErrors { first_line: 2, .. })
    ));
    let intact = extract(&mut ctx, lang, src, &file.symbols).unwrap();
    assert_eq!(intact.len(), 3);
    let rows = extract(&mut ctx, lang, &broken, &recovered.symbols).unwrap();
    assert_eq!(rows, intact);
    ctx.max_nesting = 1;
    assert_eq!(
        extract(&mut ctx, lang, src, &file.symbols),
        Err(ParseProblem::TooDeep)
    );
    ctx.max_nesting = atlas_parse::MAX_NESTING;
    ctx.timeout = Duration::ZERO;
    assert_eq!(
        extract(&mut ctx, lang, src, &file.symbols),
        Err(ParseProblem::TimedOut)
    );
    assert_eq!(extract(&mut ctx, Lang::Other, src, &[]), Ok(Vec::new()));
}
