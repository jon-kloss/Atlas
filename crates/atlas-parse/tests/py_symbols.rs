//! Python symbol extraction against committed
//! expectation files next to the fixtures in `tests/fixtures/py/`.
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

fn fixture(file: &str) -> (Vec<u8>, FileParse) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/py")
        .join(file);
    let src = std::fs::read(&path).unwrap();
    let fp = extract_as(Lang::from_path(Path::new(file)), &src);
    (src, fp)
}

fn check_with(file: &str, allow_errors: bool) {
    let (src, fp) = fixture(file);
    assert!(fp.outcome.parsed && !fp.outcome.timed_out);
    assert_eq!(fp.outcome.error_nodes, allow_errors, "{file}");
    let got = render(&src, &fp);
    let expected_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/py")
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

fn check(file: &str) {
    check_with(file, false);
}

fn get<'a>(fp: &'a FileParse, q: &str) -> &'a atlas_parse::Symbol {
    fp.symbols
        .iter()
        .find(|s| s.qualified == q)
        .unwrap_or_else(|| panic!("no symbol {q}"))
}

#[test]
fn constructs() {
    check("items.py");
}

#[test]
fn all_list_tuple_and_dynamic() {
    check("all_list.py");
    check("all_tuple.py");
    check("all_dynamic.py");
    let (_, fp) = fixture("all_list.py");
    let exported: Vec<_> = fp
        .symbols
        .iter()
        .filter(|s| s.exported)
        .map(|s| s.qualified.as_str())
        .collect();
    assert_eq!(exported, ["MAXV", "a", "d", "C", "C.m"]);
    let (_, fp) = fixture("all_dynamic.py");
    assert!(get(&fp, "x").exported && !get(&fp, "_y").exported);
}

#[test]
fn stub_file() {
    check("stub.pyi");
}

#[test]
fn python_2_syntax_keeps_what_parsed() {
    check_with("py2.py", true);
    let (_, fp) = fixture("py2.py");
    assert!(fp.symbols.iter().any(|s| s.name == "good"));
    assert!(fp.symbols.iter().any(|s| s.name == "after"));
}

#[test]
fn decorated_method_starts_at_its_decorator_and_sig_at_def() {
    let (src, fp) = fixture("items.py");
    let m = get(&fp, "Point.make");
    assert_eq!(m.kind, SymbolKind::Method);
    assert_eq!(m.start_line, 54);
    let sig = &src[m.sig.0 as usize..m.sig.1 as usize];
    assert!(
        sig.starts_with(b"async def"),
        "{:?}",
        String::from_utf8_lossy(sig)
    );
    let d = get(&fp, "decorated");
    assert_eq!(d.start_line, 28);
    assert_eq!(d.sig_lines.0, 30);
    assert_eq!(
        fp.symbols.iter().filter(|s| s.name == "decorated").count(),
        1
    );
}

#[test]
fn name_defined_in_both_branches_gets_ordinals() {
    let (_, fp) = fixture("items.py");
    let o: Vec<_> = fp
        .symbols
        .iter()
        .filter(|s| s.name == "maybe" || s.name == "impl")
        .map(|s| (&*s.qualified, s.ordinal))
        .collect();
    assert_eq!(o, [("maybe", 0), ("maybe", 1), ("impl", 0)]);
}

#[test]
fn test_markers() {
    for (file, marker) in [
        ("marker_only.py", true),
        ("marker_from.py", true),
        ("marker_try.py", true),
        ("no_marker.py", false),
        ("items.py", false),
    ] {
        assert_eq!(fixture(file).1.has_test_marker, marker, "{file}");
    }
    assert!(fixture("marker_only.py").1.symbols.is_empty());
    for src in [
        "import pytest\n",
        "import os, unittest\n",
        "import pytest.mark as m\n",
        "from pytest import fixture\n",
        "from unittest.mock import Mock\n",
        "import nose\n",
        "from hypothesis import given\n",
        "if X:\n    import pytest\n",
    ] {
        assert!(
            extract_as(Lang::Python, src.as_bytes()).has_test_marker,
            "{src}"
        );
    }
    for src in [
        "import os\n",
        "import pytester\n",
        "def f():\n    import pytest\n",
    ] {
        assert!(
            !extract_as(Lang::Python, src.as_bytes()).has_test_marker,
            "{src}"
        );
    }
}

#[test]
fn deep_nesting_does_not_overflow() {
    let mut src = String::new();
    for i in 0..3000 {
        src.push_str(&" ".repeat(i));
        src.push_str("if x:\n");
    }
    src.push_str(&" ".repeat(3000));
    src.push_str("def f(): pass\n");
    let fp = extract_as(Lang::Python, src.as_bytes());
    assert!(!fp.outcome.timed_out);
}

#[test]
fn huge_literal_constant() {
    let src = format!("BIG = [{}]\n", "1, ".repeat(20_000));
    // The test is about the result, not the speed: no machine may trip the timeout.
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.timeout = std::time::Duration::from_secs(600);
    let fp = extract_file(&mut ctx, Lang::Python, src.as_bytes());
    assert!(!fp.outcome.timed_out);
    assert_eq!(fp.symbols.len(), 1);
    assert_eq!(fp.symbols[0].kind, SymbolKind::Constant);
}

#[test]
fn review_cases() {
    let q = |src: &str| extract_as(Lang::Python, src.as_bytes());
    let fp =
        q("def make():\n    class H:\n        def run(self): ...\n        def test_x(self): ...\n");
    assert!(
        fp.symbols
            .iter()
            .filter(|s| s.name != "make")
            .all(|s| !s.exported && !s.test)
    );
    let fp =
        q("__all__ = ['\\tfoo', b'bar', 'baz']\ndef foo(): ...\ndef bar(): ...\ndef baz(): ...\n");
    let e: Vec<_> = fp.symbols.iter().map(|s| s.exported).collect();
    assert_eq!(e, [false, false, true]);
    let fp =
        q("__all__ = ['a']\n__all__ += helper.names\ndef a(): ...\ndef _b(): ...\ndef c(): ...\n");
    let e: Vec<_> = fp.symbols.iter().map(|s| s.exported).collect();
    assert_eq!(e, [true, false, true]);
}
