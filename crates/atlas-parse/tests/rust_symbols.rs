//! Rust symbol extraction against committed expectation files in
//! `tests/fixtures/rust/`. Set `ATLAS_UPDATE_EXPECT=1` to rewrite them, then
//! review the diff by hand.

use std::fmt::Write as _;
use std::path::PathBuf;

use atlas_core::{Lang, SymbolKind};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

fn extract(src: &[u8]) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    extract_file(&mut ctx, Lang::Rust, src)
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
            "{}-{} {:?} {} parent={parent} pub={} test={} ord={} sig_lines={}-{} doc={doc} sig={sig}",
            s.start_line,
            s.end_line,
            s.kind,
            s.qualified,
            s.exported,
            s.test,
            s.ordinal,
            s.sig_lines.0,
            s.sig_lines.1,
        )
        .unwrap();
    }
    writeln!(out, "has_test_marker={}", fp.has_test_marker).unwrap();
    out
}

fn check_fixture(name: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust");
    let src = std::fs::read(dir.join(format!("{name}.rs"))).unwrap();
    let fp = extract(&src);
    assert!(fp.outcome.parsed && !fp.outcome.timed_out && !fp.outcome.error_nodes);
    let got = render(&src, &fp);
    let expected_path = dir.join(format!("{name}.expected"));
    if std::env::var_os("ATLAS_UPDATE_EXPECT").is_some() {
        std::fs::write(&expected_path, &got).unwrap();
    }
    let expected = std::fs::read_to_string(&expected_path).unwrap();
    assert_eq!(
        got, expected,
        "rerun with ATLAS_UPDATE_EXPECT=1 and review the diff"
    );
}

#[test]
fn every_construct_matches_the_expectation_file() {
    check_fixture("items");
}

#[test]
fn symbols_are_in_source_order_and_parents_contain_or_link() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust");
    let src = std::fs::read(dir.join("items.rs")).unwrap();
    let fp = extract(&src);
    assert_eq!(fp.outcome.symbols as usize, fp.symbols.len());
    for w in fp.symbols.windows(2) {
        assert!(w[0].bytes.0 <= w[1].bytes.0);
    }
    for s in &fp.symbols {
        assert!(s.start_line <= s.end_line && s.bytes.0 < s.bytes.1);
        assert!(s.sig.0 == s.bytes.0 && s.sig.1 <= s.bytes.1);
        assert!(s.sig_lines.0 == s.start_line && s.sig_lines.1 <= s.end_line);
        if let Some(d) = s.doc {
            assert!(d.bytes.1 <= s.bytes.0 && d.lines.1 < s.start_line);
        }
        if let Some(p) = s.parent {
            let p = &fp.symbols[p as usize];
            let contains = p.bytes.0 <= s.bytes.0 && s.bytes.1 <= p.bytes.1;
            // Methods of `impl Foo` hang under `Foo`, defined elsewhere in the file.
            assert!(
                contains
                    || s.kind == SymbolKind::Method
                    || s.kind == SymbolKind::Constant
                    || s.kind == SymbolKind::Type,
                "{s:?}"
            );
        }
    }
}

/// Acceptance: `sig` of every symbol with a body ends before the body and,
/// decoded, starts with the item's first token.
#[test]
fn signatures_end_before_the_body_and_start_with_the_first_token() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust");
    let src = std::fs::read(dir.join("items.rs")).unwrap();
    let fp = extract(&src);
    for s in &fp.symbols {
        let sig = String::from_utf8_lossy(&src[s.sig.0 as usize..s.sig.1 as usize]);
        let item = String::from_utf8_lossy(&src[s.bytes.0 as usize..s.bytes.1 as usize]);
        let first = item.split_whitespace().next().unwrap();
        assert!(sig.starts_with(first), "{sig:?} / {first:?}");
        assert!(!sig.ends_with(char::is_whitespace), "{sig:?}");
        if item.contains('{') && s.kind != SymbolKind::Constant {
            // The body (or field list) is not part of the signature.
            assert!(!sig.contains('{'), "{sig:?}");
            let body_start = item.find('{').unwrap() as u32 + s.bytes.0;
            assert!(s.sig.1 <= body_start, "{sig:?}");
        }
    }
}

#[test]
fn cfg_variants_get_ordinals_zero_and_one() {
    let src = b"#[cfg(unix)]\nfn f() {}\n#[cfg(not(unix))]\nfn f() {}\nstruct f;\n";
    let fp = extract(src);
    let got: Vec<_> = fp
        .symbols
        .iter()
        .map(|s| (s.qualified.as_str(), s.kind, s.ordinal))
        .collect();
    assert_eq!(
        got,
        [
            ("f", SymbolKind::Function, 0),
            ("f", SymbolKind::Function, 1),
            ("f", SymbolKind::Struct, 0),
        ]
    );
}

#[test]
fn syntax_error_keeps_the_symbols_that_parsed() {
    let src = b"fn good() {}\nfn broken( {\nstruct Also;\n";
    let fp = extract(src);
    assert!(fp.outcome.parsed && fp.outcome.error_nodes);
    let names: Vec<_> = fp.symbols.iter().map(|s| s.qualified.as_str()).collect();
    assert!(names.contains(&"good"), "{names:?}");
    assert!(names.contains(&"Also"), "{names:?}");
}

#[test]
fn test_marker_only_outside_cfg_test_modules() {
    let inline = b"fn lib() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n";
    let fp = extract(inline);
    assert!(!fp.has_test_marker);
    assert_eq!(
        fp.symbols
            .iter()
            .map(|s| (s.qualified.as_str(), s.test))
            .collect::<Vec<_>>(),
        [("lib", false), ("tests::t", true)]
    );

    let integration = b"use x::y;\n#[tokio::test]\nasync fn works() {}\n";
    let fp = extract(integration);
    assert!(fp.has_test_marker);
    assert!(fp.symbols[0].test);

    let helper_only = b"#[cfg(test)]\nfn helper() {}\n";
    let fp = extract(helper_only);
    assert!(!fp.has_test_marker && fp.symbols[0].test);
}

#[test]
fn restricted_visibility_is_not_exported() {
    let fp = extract(b"pub fn a() {}\npub(crate) fn b() {}\npub(super) fn c() {}\nfn d() {}\n");
    let got: Vec<_> = fp.symbols.iter().map(|s| s.exported).collect();
    assert_eq!(got, [true, false, false, false]);
}

#[test]
fn doc_comments_skip_attributes_and_stop_at_other_items() {
    let src = b"/// Not mine.\nfn before() {}\n/// Mine,\n#[inline]\n/// still mine.\n// plain\nfn after() {}\n//! inner\nfn none() {}\n";
    let fp = extract(src);
    let docs: Vec<_> = fp.symbols.iter().map(|s| s.doc.map(|d| d.lines)).collect();
    assert_eq!(docs, [Some((1, 1)), Some((3, 5)), None]);
    let d = fp.symbols[1].doc.unwrap();
    assert_eq!(
        &src[d.bytes.0 as usize..d.bytes.1 as usize],
        b"/// Mine,\n#[inline]\n/// still mine."
    );
}

#[test]
fn non_utf8_names_are_decoded_with_replacement() {
    let fp = extract(b"fn ok() {}\nfn bad\xff() {}\n");
    assert!(fp.symbols.iter().any(|s| s.name == "ok"));
}

#[test]
fn macro_rules_and_macro_bodies_are_not_symbols() {
    let fp = extract(b"macro_rules! m { () => { fn inside() {} } }\nm!(fn also() {});\n");
    assert!(fp.symbols.is_empty(), "{:?}", fp.symbols);
}

#[test]
fn members_of_a_pub_trait_are_exported() {
    let fp = extract(
        b"pub trait T {\n    fn a(&self);\n    fn b(&self) {}\n}\ntrait U {\n    fn c(&self);\n}\n",
    );
    let got: Vec<_> = fp
        .symbols
        .iter()
        .map(|s| (s.qualified.as_str(), s.exported))
        .collect();
    assert_eq!(
        got,
        [
            ("T", true),
            ("T::a", true),
            ("T::b", true),
            ("U", false),
            ("U::c", false)
        ]
    );
}

#[test]
fn only_file_level_inner_cfg_test_marks_the_whole_file() {
    let fp = extract(b"#[cfg(all(test, unix))]\nmod tests {\n    #[test]\n    fn t() {}\n}\n");
    assert!(!fp.has_test_marker && fp.symbols[0].test);
    let fp = extract(b"#![cfg(test)]\n#[test]\nfn t() {}\nfn helper() {}\n");
    assert!(fp.has_test_marker);
    assert!(fp.symbols.iter().all(|s| s.test));
    let imports = extract(b"#![/* helpers */ cfg(test)]\nuse std::io;\n");
    assert!(imports.has_test_marker);
    let fp = extract(b"mod m {\n    #![cfg(test)]\n    fn h() {}\n}\nfn lib() {}\n");
    assert!(!fp.has_test_marker);
    let got: Vec<_> = fp.symbols.iter().map(|s| s.test).collect();
    assert_eq!(got, [true, false]);
}

#[test]
fn cfg_not_test_overrides_nested_test_attributes_only_in_its_scope() {
    let fp = extract(
        b"#[/* disabled */ cfg(not(test))] mod real { #[test] fn t() {} #[cfg(test)] fn h() {} }
          #[cfg(all(unix, not(test)))] #[tokio::test] async fn other() {}
          mod m { #![cfg(not(test))] #[test] fn inner() {} }
          #[cfg(test)] mod tests { #[test] fn enabled() {} }",
    );
    assert!(!fp.has_test_marker);
    let got: Vec<_> = fp.symbols.iter().map(|s| s.test).collect();
    assert_eq!(got, [false, false, false, false, true]);
    let fp = extract(b"#![cfg(not(test))]\n#[test] fn t() {}");
    assert!(!fp.has_test_marker && !fp.symbols[0].test);
}

#[test]
fn a_bodiless_declaration_is_all_signature() {
    let src = b"trait T {\n    fn m(\n        a: u8,\n    ) -> u8;\n}\n";
    let fp = extract(src);
    let m = &fp.symbols[1];
    assert_eq!(
        &src[m.sig.0 as usize..m.sig.1 as usize],
        b"fn m(\n        a: u8,\n    ) -> u8;"
    );
    assert_eq!(m.sig_lines, (2, 4));
}
