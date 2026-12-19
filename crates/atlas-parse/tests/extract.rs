//! The language-neutral extraction and the `parse_each` driver.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use atlas_core::{Lang, SymbolKind};
use atlas_parse::{
    FileParse, MAX_NESTING, Queries, ThreadCtx, extract_file, parse_each, parse_file,
};
use atlas_walk::{FileEntry, WalkOptions, walk};

fn extract(lang: Lang, src: &str) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, lang, src.as_bytes());
    assert!(
        fp.outcome.parsed && !fp.outcome.timed_out,
        "{:?}",
        fp.outcome
    );
    fp
}

fn outline(fp: &FileParse) -> Vec<(String, SymbolKind, Option<String>)> {
    fp.symbols
        .iter()
        .map(|s| {
            (
                s.qualified.clone(),
                s.kind,
                s.parent.map(|p| fp.symbols[p as usize].qualified.clone()),
            )
        })
        .collect()
}

fn row(q: &str, k: SymbolKind, p: Option<&str>) -> (String, SymbolKind, Option<String>) {
    (q.to_owned(), k, p.map(str::to_owned))
}

use SymbolKind::*;

#[test]
fn python_at_m0_depth() {
    let src = "def f():\n    def inner():\n        pass\nclass C:\n    def m(self):\n        pass\n    @staticmethod\n    def s():\n        pass\ndef _private():\n    pass\nclass D:\n    def __init__(self):\n        pass\n";
    let fp = extract(Lang::Python, src);
    assert_eq!(
        outline(&fp),
        [
            row("f", Function, None),
            row("f.inner", Function, Some("f")),
            row("C", Class, None),
            row("C.m", Method, Some("C")),
            row("C.s", Method, Some("C")),
            row("_private", Function, None),
            row("D", Class, None),
            row("D.__init__", Method, Some("D")),
        ]
    );
    let exported: Vec<_> = fp.symbols.iter().map(|s| s.exported).collect();
    assert_eq!(exported, [true, false, true, true, true, false, true, true]);
    let sig = &fp.symbols[0].sig;
    assert_eq!(&src.as_bytes()[sig.0 as usize..sig.1 as usize], b"def f():");
}

#[test]
fn javascript_basics() {
    let src = "export function f() {}\nfunction* g() {}\nclass K { m() {} }\n\
               export const arrow = () => 1;\nconst fe = function () {};\nconst plain = 3;\n";
    let fp = extract(Lang::JavaScript, src);
    assert_eq!(
        outline(&fp),
        [
            row("f", Function, None),
            row("g", Function, None),
            row("K", Class, None),
            row("K.m", Method, Some("K")),
            row("arrow", Function, None),
            row("fe", Function, None),
            row("plain", Constant, None),
        ]
    );
    let exported: Vec<_> = fp.symbols.iter().map(|s| s.exported).collect();
    assert_eq!(exported, [true, false, false, false, true, false, false]);
}

const TS: &str = "interface I { x: number }\nenum E { A }\ntype Alias = string;\n\
                  abstract class AC { abstract q(): void; }\nclass K { m(): void {} }\n\
                  function f(a: number): number { return a; }\nconst arrow = (): void => {};\n";

#[test]
fn typescript_and_tsx_basics() {
    let expected = [
        row("I", Interface, None),
        row("E", Enum, None),
        row("Alias", Type, None),
        row("AC", Class, None),
        row("AC.q", Method, Some("AC")),
        row("K", Class, None),
        row("K.m", Method, Some("K")),
        row("f", Function, None),
        row("arrow", Function, None),
    ];
    assert_eq!(outline(&extract(Lang::TypeScript, TS)), expected);
    let tsx = format!("{TS}function Comp() {{ return <b/>; }}\n");
    let fp = extract(Lang::Tsx, &tsx);
    assert_eq!(fp.symbols.len(), expected.len() + 1);
    assert_eq!(fp.symbols.last().unwrap().qualified, "Comp");
}

#[test]
fn c_extracts_symbols_without_changing_the_m0_counter() {
    let q = Queries::new().unwrap();
    assert!(q.extracts(Lang::C) && q.extracts_refs(Lang::C));
    let mut ctx = ThreadCtx::new(&q);
    let src = b"int add(int a, int b);\nint add(int a, int b) { return a + b; }\n";
    let fp = extract_file(&mut ctx, Lang::C, src);
    assert_eq!(parse_file(&mut ctx, Lang::C, src).symbols, 1);
    assert_eq!(fp.symbols[1].ordinal, 1);
    assert_eq!(fp.outcome.symbols, 2);
}

#[test]
fn unsupported_language_returns_nothing() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    let fp = extract_file(&mut ctx, Lang::Go, b"package main\nfunc main() {}\n");
    assert!(!fp.outcome.parsed && fp.symbols.is_empty());
}

#[test]
fn containment_follows_byte_ranges() {
    let src = "class A:\n    class B:\n        def m(self):\n            pass\n    def n(self):\n        pass\nclass C:\n    pass\n";
    let fp = extract(Lang::Python, src);
    assert_eq!(
        outline(&fp),
        [
            row("A", Class, None),
            row("A.B", Class, Some("A")),
            row("A.B.m", Method, Some("A.B")),
            row("A.n", Method, Some("A")),
            row("C", Class, None),
        ]
    );
}

#[test]
fn ordinals_count_equal_qualified_name_and_kind() {
    let fp = extract(
        Lang::Python,
        "def f():\n    pass\ndef f():\n    pass\nclass f:\n    pass\ndef f():\n    pass\n",
    );
    let got: Vec<_> = fp.symbols.iter().map(|s| (s.kind, s.ordinal)).collect();
    assert_eq!(
        got,
        [(Function, 0), (Function, 1), (Class, 0), (Function, 2)]
    );
}

#[test]
fn timeout_returns_no_symbols_and_the_context_recovers() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.timeout = std::time::Duration::ZERO;
    let big = "fn f() {}\n".repeat(50_000);
    let fp = extract_file(&mut ctx, Lang::Rust, big.as_bytes());
    assert!(fp.outcome.timed_out && fp.symbols.is_empty());
    ctx.timeout = atlas_parse::DEFAULT_TIMEOUT;
    let fp = extract_file(&mut ctx, Lang::Rust, b"fn a() {}");
    assert_eq!(fp.symbols.len(), 1);
}

#[test]
fn fingerprints_are_stable_and_distinct() {
    let a = Queries::new().unwrap();
    let b = Queries::new().unwrap();
    let langs = [
        Lang::C,
        Lang::Rust,
        Lang::Python,
        Lang::JavaScript,
        Lang::TypeScript,
        Lang::Tsx,
    ];
    let mut seen = std::collections::HashSet::new();
    for l in langs {
        assert_eq!(a.fingerprint(l), b.fingerprint(l));
        assert_ne!(a.fingerprint(l), 0);
        seen.insert(a.fingerprint(l));
    }
    // TypeScript and TSX share a query and an ABI version.
    assert_eq!(seen.len(), langs.len() - 1);
    assert_eq!(a.fingerprint(Lang::Go), 0);
}

fn tree(files: &[(String, Vec<u8>)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, bytes) in files {
        let p: PathBuf = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }
    dir
}

fn listing(dir: &tempfile::TempDir) -> Vec<FileEntry> {
    walk(&WalkOptions::new(dir.path())).files
}

fn collect(
    files: &[FileEntry],
    root: &std::path::Path,
    threads: usize,
    q: &Queries,
) -> (atlas_parse::ParseStats, Vec<Option<FileParse>>) {
    let out = Mutex::new(vec![None; files.len()]);
    let stats = parse_each(files, root, threads, q, &|i, fp| {
        let mut v = out.lock().unwrap();
        assert!(v[i].is_none(), "file {i} delivered twice");
        v[i] = Some(fp);
    })
    .unwrap();
    (stats, out.into_inner().unwrap())
}

/// Acceptance: identical results with 1, 3 and 16 threads.
#[test]
fn parse_each_is_independent_of_thread_count() {
    let mut files = Vec::new();
    for i in 0..300 {
        let (name, src) = match i % 5 {
            0 => (
                format!("src/m{i}.rs"),
                format!("pub struct S{i};\nimpl S{i} {{ fn m(&self) {{}} }}\n"),
            ),
            1 => (
                format!("py/m{i}.py"),
                format!("class C{i}:\n    def m(self):\n        pass\n"),
            ),
            2 => (format!("js/m{i}.js"), format!("function f{i}() {{}}\n")),
            3 => (
                format!("c/m{i}.c"),
                format!("int f{i}(void) {{ return 0; }}\n"),
            ),
            _ => (format!("notes/{i}.txt"), "text".to_owned()),
        };
        files.push((name, src.into_bytes()));
    }
    let dir = tree(&files);
    let listing = listing(&dir);
    let q = Queries::new().unwrap();
    let (s1, r1) = collect(&listing, dir.path(), 1, &q);
    for threads in [3, 16] {
        let (s, r) = collect(&listing, dir.path(), threads, &q);
        assert_eq!(r, r1, "{threads} threads");
        assert_eq!(s.symbols, s1.symbols);
        assert_eq!(s.per_lang, s1.per_lang);
        assert_eq!(s.threads, threads);
    }
    assert_eq!(s1.files_parsed, 240);
    assert_eq!(s1.files_skipped, 60);
    // Every parsed file was delivered; skipped ones were not.
    assert_eq!(r1.iter().filter(|r| r.is_some()).count(), 240);
    // Rust: struct + method; Python: class + method; JS and C: 1 each.
    assert_eq!(s1.symbols, 60 * 2 + 60 * 2 + 60 + 60);
}

#[test]
fn parse_each_survives_hostile_files_and_parses_the_rest() {
    let n = MAX_NESTING * 20;
    let mut files: Vec<(String, Vec<u8>)> = [
        ("bad.ts", "{a:".repeat(n * 4)),
        ("bad.js", "function f(){".repeat(n)),
        ("bad.c", "int f(){".repeat(n)),
        ("bad.rs", "fn f(){".repeat(n)),
        ("bad.py", "[{".repeat(n)),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_owned(), b.into_bytes()))
    .collect();
    files.push(("ok.rs".into(), b"fn good() {}\n".to_vec()));
    files.push(("ok.py".into(), b"def good():\n    pass\n".to_vec()));
    let dir = tree(&files);
    let listing = listing(&dir);
    let q = Queries::new().unwrap();
    for threads in [1, 2] {
        let (s, r) = collect(&listing, dir.path(), threads, &q);
        assert_eq!(s.files_parsed, 2, "{s:?}");
        assert_eq!(s.symbols, 2, "{s:?}");
        assert_eq!(s.parse_failures, 5, "{s:?}");
        let too_deep = r.iter().flatten().filter(|f| f.outcome.too_deep).count();
        assert_eq!(too_deep, 5);
        assert!(
            r.iter()
                .flatten()
                .filter(|f| f.outcome.too_deep)
                .all(|f| f.symbols.is_empty())
        );
    }
}
