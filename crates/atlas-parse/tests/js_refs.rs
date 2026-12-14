//! JavaScript imports and references against hand-written lists: ES modules
//! (`tests/fixtures/js/refs.mjs`), CommonJS (`refs.cjs`) and JSX
//! (`refs.jsx`), and the cases around them: syntax errors, minified code,
//! non-literal specifiers.

mod common;

use atlas_core::Lang;
use common::{assert_positions, extract, imports, refs};

const ESM: &str = include_str!("fixtures/js/refs.mjs");
const CJS: &str = include_str!("fixtures/js/refs.cjs");
const JSX: &str = include_str!("fixtures/js/refs.jsx");

const ESM_IMPORTS: &[&str] = &[
    r#"1 Default 0 "./def.js" [default as def] in -"#,
    r#"2 Default 0 "../lib/mod" [default as def2] in -"#,
    r#"2 Named 0 "../lib/mod" [a, b as c] in -"#,
    r#"3 Default 0 "@scope/pkg" [default as def3] in -"#,
    r#"3 Namespace 0 "@scope/pkg" [* as ns] in -"#,
    r#"4 Namespace 0 "all" [* as all] in -"#,
    r#"5 SideEffect 0 "./side-effect.css" [] in -"#,
    r#"6 Named 0 "empty" [] in -"#,
    r#"7 ReExport 0 "./reexport" [a as aa, b] in -"#,
    r#"8 ReExport 0 "./star" [] in -"#,
    r#"9 ReExport 0 "./star2" [* as q] in -"#,
    r#"11 Named 0 "./lazy.js" [] in loaded"#,
    r#"33 Require 0 "not-an-import-here-in-esm" [* as y] in local"#,
];

const ESM_REFS: &[&str] = &[
    r#"15:20 Inherit ""|Base in Shape"#,
    r#"20:9 Call "this"|area in Shape.draw"#,
    r#"21:10 Call "super"|draw in Shape.draw"#,
    r#"22:16 Call "ctx.canvas"|fit in Shape.draw"#,
    r#"23:4 Call ""|helper in Shape.draw"#,
    r#"24:15 Call "other.deep"|call in Shape.draw"#,
    r#"25:15 Call ""|Point in Shape.draw"#,
    r#"28:21 Inherit "ns"|Parent in Sub"#,
    r#"29:27 Call ""|mixin in Anon"#,
    r#"32:23 Call "lib"|Thing in local"#,
    r#"34:9 Call ""|def in local"#,
    r#"34:18 Call ""|b in local"#,
    r#"34:29 Call "all"|go in local"#,
    r#"36:0 Call ""|local in -"#,
];

const CJS_IMPORTS: &[&str] = &[
    r#"1 Require 0 "fs" [* as fs] in fs"#,
    r#"2 Require 0 "./io" [readFile, join as pathJoin] in -"#,
    r#"3 Require 0 "./destructured" [a, c as renamed] in -"#,
    r#"4 Require 0 "./old" [member as old] in -"#,
    r#"6 Require 0 "./tmpl" [* as web] in web"#,
    r#"7 Require 0 "./bare" [] in -"#,
    r#"9 Require 0 "./helper" [] in -"#,
    r#"15 Require 0 "./inner" [* as inner] in run"#,
    r#"20 Require 0 "./base" [] in Runner"#,
];

const CJS_REFS: &[&str] = &[
    r#"16:2 Call ""|readFile in run"#,
    r#"16:16 Call "readFile(arg)"|then in run"#,
    r#"16:32 Call "inner"|go in run"#,
    r#"17:5 Call "fs"|readFileSync in run"#,
    r#"18:13 Call ""|Runner in run"#,
    r#"18:25 Call "new Runner(arg)"|start in run"#,
    r#"20:39 Inherit "require(\"./base\")"|Base in Runner"#,
];

const JSX_IMPORTS: &[&str] = &[
    r#"1 Default 0 "react" [default as React] in -"#,
    r#"2 Named 0 "./button" [Button] in -"#,
    r#"3 Namespace 0 "./ui" [* as ui] in -"#,
];

const JSX_REFS: &[&str] = &[
    r#"8:7 Call ""|Button in App"#,
    r#"8:35 Call "items"|push in App"#,
    r#"9:10 Call "ui"|Panel in App"#,
    r#"10:9 Call ""|Item in App"#,
    r#"15:13 Call "items"|map in App"#,
    r#"15:23 Call ""|Row in App"#,
];

fn check(src: &str, imports_want: &[&str], refs_want: &[&str]) {
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert!(!fp.outcome.error_nodes);
    assert_eq!(imports(&fp), imports_want);
    assert_eq!(refs(&fp), refs_want);
    assert_positions(&fp, src);
}

#[test]
fn es_modules_match_their_list() {
    check(ESM, ESM_IMPORTS, ESM_REFS);
}

#[test]
fn commonjs_matches_its_list() {
    check(CJS, CJS_IMPORTS, CJS_REFS);
}

#[test]
fn jsx_matches_its_list() {
    check(JSX, JSX_IMPORTS, JSX_REFS);
}

#[test]
fn non_literal_specifiers_record_nothing() {
    let src = "require(a);\nrequire();\nrequire(`x${y}`);\nrequire('a' + 'b');\nimport(b);\nimport(`c${d}`);\nimport();\nconst e = require(f);\n";
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert!(!fp.outcome.error_nodes);
    assert!(imports(&fp).is_empty(), "{:?}", imports(&fp));
    // Calls to `require` are imports or nothing, never a call record.
    assert!(refs(&fp).is_empty(), "{:?}", refs(&fp));
}

#[test]
fn export_of_an_imported_name_is_a_re_export() {
    // `export { .. }` with no source: only the imported names, grouped by
    // module, as imported there.
    let src = "import D from './d';\nimport { a as b, c } from './m';\nimport * as ns from './n';\nconst own = 1;\nexport { D, b as bee, own, ns, c };\nexport { missing };\n";
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert_eq!(
        imports(&fp),
        [
            r#"1 Default 0 "./d" [default as D] in -"#,
            r#"2 Named 0 "./m" [a as b, c] in -"#,
            r#"3 Namespace 0 "./n" [* as ns] in -"#,
            r#"5 ReExport 0 "./d" [default as D] in -"#,
            r#"5 ReExport 0 "./m" [a as bee, c as c] in -"#,
            r#"5 ReExport 0 "./n" [* as ns] in -"#,
        ]
    );
}

#[test]
fn require_binding_forms() {
    let src = "const a = require('a');\nlet b = require('b');\nvar {c, d: e} = require('c');\nconst [f] = require('f');\nconst g = require('g').h;\nconst i = require('i')();\nuse(require('j'));\n";
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert_eq!(
        imports(&fp),
        [
            r#"1 Require 0 "a" [* as a] in a"#,
            r#"2 Require 0 "b" [* as b] in -"#,
            r#"3 Require 0 "c" [c, d as e] in -"#,
            r#"4 Require 0 "f" [] in -"#,
            r#"5 Require 0 "g" [h as g] in g"#,
            r#"6 Require 0 "i" [] in i"#,
            r#"7 Require 0 "j" [] in -"#,
        ]
    );
}

#[test]
fn optional_chaining_and_receivers() {
    let src = "a?.b.c();\na.b?.c();\nthis.m();\nthis.x.n();\nsuper.o();\nx.y?.();\nnew a.b.C();\nf()();\n(g || h)();\na[b]();\n";
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert_eq!(
        refs(&fp),
        [
            r#"1:5 Call "a.b"|c in -"#,
            r#"2:5 Call "a.b"|c in -"#,
            r#"3:5 Call "this"|m in -"#,
            r#"4:7 Call "this.x"|n in -"#,
            r#"5:6 Call "super"|o in -"#,
            r#"6:2 Call "x"|y in -"#,
            r#"7:8 Call "a.b"|C in -"#,
            r#"8:0 Call ""|f in -"#,
        ]
    );
    assert_positions(&fp, src);
}

#[test]
fn syntax_errors_yield_what_parsed() {
    let src = "import a from 'a';\nfunction ( {{\nrequire('b');\nconst x = foo(1);\nimport {c} from 'c'\nclass K extends L { m( }\n";
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert!(fp.outcome.error_nodes);
    let got = imports(&fp);
    assert!(got.iter().any(|l| l.contains("\"a\"")), "{got:?}");
    assert!(got.iter().any(|l| l.contains("\"c\"")), "{got:?}");
    let got = refs(&fp);
    assert!(got.iter().any(|l| l.contains("|foo in")), "{got:?}");
}

#[test]
fn minified_code_does_not_panic_and_finds_its_references() {
    let mut src = String::from("\"use strict\";var a=require(\"./m\"),b=a.x;");
    for i in 0..2_000 {
        src.push_str(&format!(
            "function f{i}(e){{return e.g(f{}(e),new C{i}(1))}}",
            i + 1
        ));
    }
    src.push_str("export{f0 as z};");
    let fp = extract(Lang::JavaScript, src.as_bytes());
    assert_eq!(fp.refs.imports.len(), 1);
    assert_eq!(fp.refs.refs.len(), 6_000);
    assert_positions(&fp, &src);
}

#[test]
fn invalid_utf8_does_not_panic() {
    let mut src = b"import a from 'caf\xe9';\nf('\xff');\n".to_vec();
    src.extend_from_slice(b"x.y();\n");
    let fp = extract(Lang::JavaScript, &src);
    assert_eq!(fp.refs.imports.len(), 1);
    assert!(fp.refs.refs.iter().any(|r| r.name == "y"));
}

#[test]
fn strings_in_a_qualifier_stay_as_written() {
    let fp = extract(Lang::JavaScript, b"get(\"x!.y\").run();\na?.b.c();\n");
    assert_eq!(
        refs(&fp),
        [
            r#"1:0 Call ""|get in -"#,
            r#"1:12 Call "get(\"x!.y\")"|run in -"#,
            r#"2:5 Call "a.b"|c in -"#,
        ]
    );
}
