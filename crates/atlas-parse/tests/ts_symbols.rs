//! TypeScript, TSX, JavaScript and JSX symbol extraction against committed
//! expectation files next to the fixtures in `tests/fixtures/{ts,js}/`.
//! Set `ATLAS_UPDATE_EXPECT=1` to rewrite them, then review the diff by hand.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use atlas_core::{Lang, SymbolKind};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

fn extract_as(lang: Lang, src: &[u8]) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    extract_file(&mut ctx, lang, src)
}

fn render(src: &[u8], fp: &FileParse) -> String {
    let mut out = String::new();
    for s in &fp.symbols {
        let parent = s
            .parent
            .map_or("-".to_owned(), |p| fp.symbols[p as usize].qualified.clone());
        let sig = String::from_utf8_lossy(&src[s.sig.0 as usize..s.sig.1 as usize]);
        let sig = sig.split_whitespace().collect::<Vec<_>>().join(" ");
        let doc = s
            .doc
            .map_or("-".to_owned(), |d| format!("{}-{}", d.lines.0, d.lines.1));
        writeln!(
            out,
            "{}-{} {:?} {} parent={parent} exported={} test={} ord={} doc={doc} sig={sig}",
            s.start_line, s.end_line, s.kind, s.qualified, s.exported, s.test, s.ordinal,
        )
        .unwrap();
    }
    writeln!(out, "has_test_marker={}", fp.has_test_marker).unwrap();
    out
}

fn fixture(dir: &str, file: &str) -> (Vec<u8>, FileParse) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(dir)
        .join(file);
    let src = std::fs::read(&path).unwrap();
    let fp = extract_as(Lang::from_path(Path::new(file)), &src);
    (src, fp)
}

fn check(dir: &str, file: &str) {
    let (src, fp) = fixture(dir, file);
    assert!(fp.outcome.parsed && !fp.outcome.timed_out && !fp.outcome.error_nodes);
    let got = render(&src, &fp);
    let expected_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(dir)
        .join(format!("{file}.expected"));
    if std::env::var_os("ATLAS_UPDATE_EXPECT").is_some() {
        std::fs::write(&expected_path, &got).unwrap();
    }
    let expected = std::fs::read_to_string(&expected_path).unwrap();
    assert_eq!(
        got, expected,
        "{file}: rerun with ATLAS_UPDATE_EXPECT=1 and review the diff"
    );
}

#[test]
fn typescript_constructs() {
    check("ts", "items.ts");
}

#[test]
fn tsx_constructs() {
    check("ts", "comp.tsx");
}

#[test]
fn declaration_file() {
    check("ts", "types.d.ts");
}

#[test]
fn javascript_constructs() {
    check("js", "items.js");
}

#[test]
fn jsx_constructs() {
    check("js", "comp.jsx");
}

#[test]
fn esm_module() {
    check("js", "esm.mjs");
}

#[test]
fn commonjs_module() {
    check("js", "cjs.cjs");
}

#[test]
fn test_files_and_a_function_named_test() {
    check("ts", "vitest.test.ts");
    check("ts", "named_test.ts");
    check("js", "named_test.js");
    assert!(fixture("ts", "vitest.test.ts").1.has_test_marker);
    assert!(!fixture("ts", "named_test.ts").1.has_test_marker);
    assert!(!fixture("js", "named_test.js").1.has_test_marker);
    assert!(fixture("js", "esm.mjs").1.has_test_marker);
}

fn names(fp: &FileParse) -> Vec<(&str, SymbolKind, u16)> {
    fp.symbols
        .iter()
        .map(|s| (s.qualified.as_str(), s.kind, s.ordinal))
        .collect()
}

#[test]
fn overloaded_function_is_one_function_and_interface_overloads_keep_ordinals() {
    let src = b"function f(a: number): void;\nfunction f(a: string): void;\nfunction f(a: any) {}\ninterface I { m(a: number): void; m(a: string): void }\nclass C { m(a: number): void; m(a: any) {} }\ndeclare function g(): void;\n";
    let fp = extract_as(Lang::TypeScript, src);
    assert_eq!(
        names(&fp),
        [
            ("f", SymbolKind::Function, 0),
            ("I", SymbolKind::Interface, 0),
            ("I.m", SymbolKind::Method, 0),
            ("I.m", SymbolKind::Method, 1),
            ("C", SymbolKind::Class, 0),
            ("C.m", SymbolKind::Method, 0),
            ("g", SymbolKind::Function, 0),
        ]
    );
}

#[test]
fn export_clause_after_the_definition_marks_it_exported() {
    let src = b"function a() {}\nfunction b() {}\nexport { a as c };\n";
    let fp = extract_as(Lang::TypeScript, src);
    let flags: Vec<_> = fp.symbols.iter().map(|s| (&*s.name, s.exported)).collect();
    assert_eq!(flags, [("a", true), ("b", false)]);
    let fp = extract_as(
        Lang::JavaScript,
        b"function a() {}\nexport { a as c } from './m';\n",
    );
    assert!(!fp.symbols[0].exported);
}

#[test]
fn import_of_a_test_framework_sets_the_marker() {
    for m in [
        "vitest",
        "jest",
        "@jest/globals",
        "mocha",
        "node:test",
        "@playwright/test",
        "cypress",
        "ava",
        "tap",
        "bun:test",
    ] {
        for src in [
            format!("import x from '{m}';\n"),
            format!("const x = require(\"{m}\");\n"),
        ] {
            assert!(
                extract_as(Lang::TypeScript, src.as_bytes()).has_test_marker,
                "{src}"
            );
            assert!(
                extract_as(Lang::JavaScript, src.as_bytes()).has_test_marker,
                "{src}"
            );
        }
    }
    for src in [
        "import x from 'vitest/config';\n",
        "import type { Mock } from 'vitest';\n",
        "function test() {}\ntest();\n",
    ] {
        assert!(
            !extract_as(Lang::TypeScript, src.as_bytes()).has_test_marker,
            "{src}"
        );
    }
}

#[test]
fn syntax_error_keeps_the_symbols_that_parsed() {
    let src = b"export function good() {}\nconst broken = ;\nexport interface Also {}\n";
    for lang in [Lang::TypeScript, Lang::Tsx] {
        let fp = extract_as(lang, src);
        assert!(fp.outcome.parsed && fp.outcome.error_nodes);
        let n: Vec<_> = fp.symbols.iter().map(|s| s.qualified.as_str()).collect();
        assert!(n.contains(&"good") && n.contains(&"Also"), "{n:?}");
    }
    let fp = extract_as(
        Lang::JavaScript,
        b"function good() {}\nclass { \nfunction after() {}\n",
    );
    assert!(fp.outcome.error_nodes);
    assert!(fp.symbols.iter().any(|s| s.name == "good"));
}

#[test]
fn symbols_are_in_source_order_and_parents_contain_their_members() {
    for (dir, file) in [("ts", "items.ts"), ("ts", "comp.tsx"), ("js", "items.js")] {
        let (src, fp) = fixture(dir, file);
        for w in fp.symbols.windows(2) {
            assert!(w[0].bytes.0 <= w[1].bytes.0);
        }
        for s in &fp.symbols {
            assert!(s.start_line <= s.end_line && s.bytes.0 < s.bytes.1);
            assert!(s.sig.0 == s.bytes.0 && s.sig.1 <= s.bytes.1);
            if let Some(d) = s.doc {
                assert!(d.bytes.1 <= s.bytes.0 && d.lines.1 < s.start_line, "{s:?}");
                assert!(src[d.bytes.0 as usize..].starts_with(b"/**"));
            }
            if let Some(p) = s.parent {
                let p = &fp.symbols[p as usize];
                assert!(p.bytes.0 <= s.bytes.0 && s.bytes.1 <= p.bytes.1, "{s:?}");
            }
        }
    }
}

#[test]
fn hostile_inputs_finish() {
    // Deep JSX nesting and one very long line, as in the #71 harness.
    let mut deep = String::from("export const A = () => ");
    for _ in 0..2000 {
        deep.push_str("<div>");
    }
    for _ in 0..2000 {
        deep.push_str("</div>");
    }
    deep.push_str(";\n");
    let fp = extract_as(Lang::Tsx, deep.as_bytes());
    // Either too deep (reported, no symbols) or parsed with `A` found.
    assert!(
        fp.outcome.too_deep || fp.outcome.timed_out || fp.symbols.iter().any(|s| s.name == "A"),
        "{:?}",
        fp.outcome
    );

    let line = format!("export const x = [{}];\n", "1,".repeat(500_000));
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.timeout = std::time::Duration::from_secs(120);
    let fp = extract_file(&mut ctx, Lang::TypeScript, line.as_bytes());
    assert!(fp.outcome.parsed, "{:?}", fp.outcome);
    assert_eq!(fp.symbols.len(), 1, "{:?}", fp.outcome);
}

#[test]
fn import_require_form_and_doc_on_first_overload() {
    let fp = extract_as(Lang::TypeScript, b"import jest = require(\"jest\");\n");
    assert!(fp.has_test_marker);
    let src = b"/** Parses. */\nfunction parse(a: string): X;\nfunction parse(a: number): X;\nfunction parse(a: any) {}\n/** @license */\n\n\nfunction other() {}\n";
    let fp = extract_as(Lang::TypeScript, src);
    assert!(fp.symbols[0].doc.is_some());
    assert!(fp.symbols[1].doc.is_none());
}
