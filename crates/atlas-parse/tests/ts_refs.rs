//! TypeScript and TSX imports and references against hand-written lists
//! (`tests/fixtures/ts/refs.ts`, `refs.tsx`), and the cases around them:
//! the input of bug #254, type parameters in scope, built-in types.

mod common;

use atlas_core::Lang;
use common::{assert_positions, extract, imports, refs};

const TS: &str = include_str!("fixtures/ts/refs.ts");
const TSX: &str = include_str!("fixtures/ts/refs.tsx");

const TS_IMPORTS: &[&str] = &[
    r#"1 Named 0 "./config" [Config] in -"#,
    r#"2 Named 0 "./load" [Opts, load as loadIt] in -"#,
    r#"3 Default 0 "./ns" [default as Default] in -"#,
    r#"3 Namespace 0 "./ns" [* as ns] in -"#,
    r#"4 Require 0 "fs" [* as fs] in -"#,
    r#"6 SideEffect 0 "./polyfill" [] in -"#,
    r#"7 ReExport 0 "./shape" [Shape] in -"#,
    r#"8 ReExport 0 "./all" [] in -"#,
    r#"44 Named 0 "./a" [] in typeofImport"#,
];

const TS_REFS: &[&str] = &[
    r#"11:26 Inherit ""|Base in Repo"#,
    r#"11:41 Inherit "other"|Named in Repo"#,
    r#"13:17 TypeUse ""|Result in Repo.save"#,
    r#"16:30 TypeUse ""|Config in Service"#,
    r#"16:46 Inherit ""|Parent in Service"#,
    r#"16:73 Inherit ""|Repo in Service"#,
    r#"16:78 TypeUse ""|Item in Service"#,
    r#"16:88 Inherit "ns"|Disposable in Service"#,
    r#"16:100 Inherit ""|Plain in Service"#,
    r#"17:38 TypeUse ""|Entry in Service"#,
    r#"17:51 Call ""|Map in Service"#,
    r#"18:28 TypeUse ""|Repo in Service.constructor"#,
    r#"18:33 TypeUse ""|Item in Service.constructor"#,
    r#"18:47 TypeUse ""|Opts in Service.constructor"#,
    r#"21:23 TypeUse ""|Output in Service.run"#,
    r#"22:25 TypeUse ""|Config in Service.run"#,
    r#"23:29 TypeUse ""|Config in Service.run"#,
    r#"24:20 TypeUse ""|defaults in Service.run"#,
    r#"25:23 TypeUse "ns"|shared in Service.run"#,
    r#"26:24 Call "this.repo"|find in Service.run"#,
    r#"26:29 TypeUse ""|Item in Service.run"#,
    r#"26:39 Call "this.repo.find<Item>(1)"|then in Service.run"#,
    r#"26:48 TypeUse ""|Item in Service.run"#,
    r#"27:9 Call "this"|handle in Service.run"#,
    r#"28:4 Call ""|loadIt in Service.run"#,
    r#"28:11 TypeUse ""|Wrapper in Service.run"#,
    r#"28:19 TypeUse ""|Inner in Service.run"#,
    r#"29:15 Call ""|Output in Service.run"#,
    r#"31:40 TypeUse ""|Local in Service.other"#,
    r#"32:17 TypeUse ""|Local in Service.other.Inner"#,
    r#"33:13 TypeUse ""|Inner in Service.other"#,
    r#"37:30 Inherit ""|Plain in Abs"#,
    r#"38:17 TypeUse ""|Local in Abs.go"#,
    r#"41:35 TypeUse ""|Conditional in Mapped"#,
    r#"41:49 TypeUse ""|P in Mapped"#,
    r#"42:42 TypeUse ""|Elem in Cond"#,
    r#"42:47 TypeUse ""|U in Cond"#,
    r#"48:25 Inherit ""|Z in "m".Q"#,
];

const TSX_IMPORTS: &[&str] = &[
    r#"1 Default 0 "react" [default as React] in -"#,
    r#"2 Named 0 "./panel" [Panel, Props] in -"#,
];

const TSX_REFS: &[&str] = &[
    r#"4:24 Inherit ""|Props in Local"#,
    r#"6:52 TypeUse "JSX"|Element in Card"#,
    r#"7:20 TypeUse ""|Local in Card"#,
    r#"9:5 Call ""|Panel in Card"#,
    r#"9:11 TypeUse ""|Local in Card"#,
    r#"10:13 Call "Inner"|Part in Card"#,
    r#"10:30 TypeUse ""|Local in Card"#,
    r#"15:25 Inherit "React"|Component in Page"#,
    r#"15:35 TypeUse ""|Props in Page"#,
    r#"15:42 TypeUse ""|State in Page"#,
    r#"17:12 Call ""|Card in Page.render"#,
];

fn check(lang: Lang, src: &str, imports_want: &[&str], refs_want: &[&str]) {
    let fp = extract(lang, src.as_bytes());
    assert!(!fp.outcome.error_nodes);
    assert_eq!(imports(&fp), imports_want);
    assert_eq!(refs(&fp), refs_want);
    assert_positions(&fp, src);
}

#[test]
fn typescript_matches_its_list() {
    check(Lang::TypeScript, TS, TS_IMPORTS, TS_REFS);
}

#[test]
fn tsx_matches_its_list() {
    check(Lang::Tsx, TSX, TSX_IMPORTS, TSX_REFS);
}

#[test]
fn bug_254_input_does_not_panic_and_yields_its_other_references() {
    let src = "import { a } from './a';\nfoo<typeof import(\"./a\")>();\nconst x: Known = bar();\n";
    for lang in [Lang::TypeScript, Lang::Tsx] {
        let fp = extract(lang, src.as_bytes());
        let got = refs(&fp);
        assert!(got.iter().any(|l| l.contains("|bar in")), "{got:?}");
        assert!(got.iter().any(|l| l.contains("|Known in")), "{got:?}");
        assert!(imports(&fp).iter().any(|l| l.contains("\"./a\" [a]")));
    }
}

#[test]
fn syntax_errors_yield_what_parsed() {
    let src = "import a from 'a';\nclass K extends L { m( }\nlet y: Known = f(1);\n";
    let fp = extract(Lang::TypeScript, src.as_bytes());
    assert!(fp.outcome.error_nodes);
    assert_eq!(imports(&fp).len(), 1);
    let got = refs(&fp);
    assert!(got.iter().any(|l| l.contains("|f in")), "{got:?}");
    assert!(got.iter().any(|l| l.contains("|Known in")), "{got:?}");
}

#[test]
fn type_parameters_and_built_ins_are_not_type_uses() {
    let src = "function f<T, U extends T>(a: T, b: U, c: Promise<Local>, d: Array<T>, e: Record<string, U>): Foo<T> {}\nclass C<X> { m<Y>(a: X, b: Y, c: Other): X {} }\nlet z: T;\ntype Alias<P> = Pick<P, K> & ns.Promise<Q>;\n";
    let fp = extract(Lang::TypeScript, src.as_bytes());
    assert_eq!(
        refs(&fp),
        [
            r#"1:50 TypeUse ""|Local in f"#,
            r#"1:94 TypeUse ""|Foo in f"#,
            r#"2:33 TypeUse ""|Other in C.m"#,
            r#"3:7 TypeUse ""|T in -"#,
            r#"4:24 TypeUse ""|K in Alias"#,
            r#"4:32 TypeUse "ns"|Promise in Alias"#,
            r#"4:40 TypeUse ""|Q in Alias"#,
        ]
    );
    assert_positions(&fp, src);
}

#[test]
fn heritage_forms() {
    let src = "class A extends B<T> implements I, J<K>, n.L {}\ninterface M extends N, o.P<Q> {}\nclass R extends mixin(S) {}\n";
    let fp = extract(Lang::TypeScript, src.as_bytes());
    assert_eq!(
        refs(&fp),
        [
            r#"1:16 Inherit ""|B in A"#,
            r#"1:18 TypeUse ""|T in A"#,
            r#"1:32 Inherit ""|I in A"#,
            r#"1:35 Inherit ""|J in A"#,
            r#"1:37 TypeUse ""|K in A"#,
            r#"1:43 Inherit "n"|L in A"#,
            r#"2:20 Inherit ""|N in M"#,
            r#"2:25 Inherit "o"|P in M"#,
            r#"2:27 TypeUse ""|Q in M"#,
            r#"3:16 Call ""|mixin in R"#,
        ]
    );
    assert_positions(&fp, src);
}

#[test]
fn import_forms() {
    let src = "import type { A } from 'a';\nimport T, { type B } from 'b';\nimport x = require('c');\nexport type { D } from 'd';\nexport = e;\nimport f = g.h;\nconst i = require('i');\nimport('j');\n";
    let fp = extract(Lang::TypeScript, src.as_bytes());
    assert_eq!(
        imports(&fp),
        [
            r#"1 Named 0 "a" [A] in -"#,
            r#"2 Default 0 "b" [default as T] in -"#,
            r#"2 Named 0 "b" [B] in -"#,
            r#"3 Require 0 "c" [* as x] in -"#,
            r#"4 ReExport 0 "d" [D] in -"#,
            r#"7 Require 0 "i" [* as i] in i"#,
            r#"8 Named 0 "j" [] in -"#,
        ]
    );
}
