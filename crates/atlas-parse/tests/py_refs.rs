//! Python imports and references against hand-written lists
//! (`tests/fixtures/py/refs.py`, `pkg_init.py`), and the cases around them:
//! syntax errors, Python 2 source, dynamic forms, scopes.

mod common;

use atlas_core::Lang;
use common::{assert_positions, extract, imports, refs};

const FIXTURE: &str = include_str!("fixtures/py/refs.py");
const INIT: &str = include_str!("fixtures/py/pkg_init.py");

const FIXTURE_IMPORTS: &[&str] = &[
    r#"1 Namespace 0 "os" [] in -"#,
    r#"2 Namespace 0 "os.path" [* as osp] in -"#,
    r#"2 Namespace 0 "sys" [] in -"#,
    r#"3 Namespace 0 "a.b" [] in -"#,
    r#"4 Named 0 "collections" [OrderedDict as OD, defaultdict] in -"#,
    r#"5 Named 1 "" [sibling] in -"#,
    r#"6 Named 1 "util" [helper, other as o] in -"#,
    r#"7 Named 2 "" [up] in -"#,
    r#"8 Named 2 "pkg.mod" [Deep, Deeper as D2] in -"#,
    r#"10 Glob 3 "top" [] in -"#,
    r#"11 Named 0 "typing" [Optional, Literal, TYPE_CHECKING] in -"#,
    r#"15 Named 1 "models" [Model] in -"#,
    r#"26 Namespace 0 "json" [] in Widget.method"#,
    r#"39 Namespace 0 "yaml" [] in use"#,
];

const FIXTURE_REFS: &[&str] = &[
    r#"18:1 Call ""|decorator in Widget"#,
    r#"19:5 Call "pkg"|deco in Widget"#,
    r#"20:7 Call "plain"|attr in Widget"#,
    r#"21:13 Inherit ""|Base in Widget"#,
    r#"21:23 Inherit "pkg"|Mixin in Widget"#,
    r#"21:30 Inherit ""|Generic in Widget"#,
    r#"22:10 TypeUse ""|int in Widget"#,
    r#"25:29 TypeUse ""|Widget in Widget.method"#,
    r#"25:45 TypeUse ""|Optional in Widget.method"#,
    r#"25:54 TypeUse ""|Model in Widget.method"#,
    r#"25:76 TypeUse "pkg"|Result in Widget.method"#,
    r#"27:13 Call "self"|helper in Widget.method"#,
    r#"28:19 Call "self.cache"|get in Widget.method"#,
    r#"29:8 Call ""|helper in Widget.method"#,
    r#"30:20 Call "json"|dumps in Widget.method"#,
    r#"30:29 Call "os"|getcwd in Widget.method"#,
    r#"32:5 Call ""|property in Widget.prop"#,
    r#"33:31 TypeUse "pkg.sub"|Thing in Widget.prop"#,
    r#"34:15 Call ""|super in Widget.prop"#,
    r#"37:11 TypeUse ""|list in use"#,
    r#"37:16 TypeUse ""|dict in use"#,
    r#"37:21 TypeUse ""|str in use"#,
    r#"37:26 TypeUse ""|Foo in use"#,
    r#"37:36 TypeUse ""|Foo in use"#,
    r#"37:51 TypeUse ""|Callable in use"#,
    r#"37:61 TypeUse ""|Bar in use"#,
    r#"37:67 TypeUse ""|Baz in use"#,
    r#"37:76 TypeUse ""|Literal in use"#,
    r#"43:8 TypeUse ""|Quoted in use"#,
    r#"44:16 Call "yaml"|load in use"#,
    r#"44:21 Call ""|OD in use"#,
    r#"47:13 TypeUse ""|list in -"#,
    r#"47:18 TypeUse ""|Item in -"#,
    r#"50:18 Inherit ""|Base2 in Generic2"#,
];

const PKG_INIT_IMPORTS: &[&str] = &[
    r#"2 Named 1 "core" [Engine, run as _run] in -"#,
    r#"3 Glob 1 "errors" [] in -"#,
    r#"4 Named 1 "" [errors as errs] in -"#,
    r#"5 Namespace 0 "pkg.core" [] in -"#,
];

const PKG_INIT_REFS: &[&str] = &[];

fn check(src: &str, imports_want: &[&str], refs_want: &[&str]) {
    let fp = extract(Lang::Python, src.as_bytes());
    assert!(!fp.outcome.error_nodes);
    assert_eq!(imports(&fp), imports_want);
    assert_eq!(refs(&fp), refs_want);
    assert_positions(&fp, src);
}

#[test]
fn fixture_matches_its_list() {
    check(FIXTURE, FIXTURE_IMPORTS, FIXTURE_REFS);
}

#[test]
fn package_init_matches_its_list() {
    check(INIT, PKG_INIT_IMPORTS, PKG_INIT_REFS);
}

#[test]
fn syntax_errors_yield_what_parsed() {
    let src = include_str!("fixtures/py/py2.py");
    let fp = extract(Lang::Python, src.as_bytes());
    assert!(fp.outcome.error_nodes);
    // Nothing panics and the function that parsed is still a symbol.
    assert!(fp.symbols.iter().any(|s| s.name == "good"));
    let src = "import ok\nfrom . import fine\nx = = f(1)\ndef g(a: Known): y.z()\n";
    let fp = extract(Lang::Python, src.as_bytes());
    assert!(fp.outcome.error_nodes);
    let got = imports(&fp);
    assert_eq!(got.len(), 2, "{got:?}");
    let got = refs(&fp);
    assert!(got.iter().any(|l| l.contains("|f in")), "{got:?}");
    assert!(got.iter().any(|l| l.contains("|Known in g")), "{got:?}");
    assert!(got.iter().any(|l| l.contains("\"y\"|z in g")), "{got:?}");
}

#[test]
fn level_counts_dots_and_a_dotted_name_loses_whitespace() {
    let src = "from .... import a\nfrom . a . b import c\nimport p . q as r\nfrom ..x import (\n    s,\n    t as u,\n)\n";
    let fp = extract(Lang::Python, src.as_bytes());
    assert_eq!(
        imports(&fp),
        [
            r#"1 Named 4 "" [a] in -"#,
            r#"2 Named 1 "a.b" [c] in -"#,
            r#"3 Namespace 0 "p.q" [* as r] in -"#,
            r#"4 Named 2 "x" [s, t as u] in -"#,
        ]
    );
}

#[test]
fn only_names_and_dotted_names_are_annotations() {
    let src = r#"
def f(a: "Plain", b: "a.b.C", c: "x y", d: "List[int]", e: Literal["lit"], f: typing.Literal["lit2"], g: "", h: "1x"): ...
v = a | b
w: int | None | x.Y = 1
"#;
    let fp = extract(Lang::Python, src.as_bytes());
    assert_eq!(
        refs(&fp),
        [
            r#"2:10 TypeUse ""|Plain in f"#,
            r#"2:26 TypeUse "a.b"|C in f"#,
            r#"2:59 TypeUse ""|Literal in f"#,
            r#"2:85 TypeUse "typing"|Literal in f"#,
            r#"4:3 TypeUse ""|int in -"#,
            r#"4:18 TypeUse "x"|Y in -"#,
        ]
    );
    assert_positions(&fp, src);
}

#[test]
fn class_keywords_and_generic_bases() {
    let src = "class A(B, pkg.C, D[int], e.F[str], metaclass=M, **kw): pass\nclass N: pass\nclass P(): pass\n";
    let fp = extract(Lang::Python, src.as_bytes());
    assert_eq!(
        refs(&fp),
        [
            r#"1:8 Inherit ""|B in A"#,
            r#"1:15 Inherit "pkg"|C in A"#,
            r#"1:18 Inherit ""|D in A"#,
            r#"1:28 Inherit "e"|F in A"#,
        ]
    );
}

#[test]
fn imports_inside_functions_and_try_blocks_have_scopes() {
    let src = "def f():\n    import a\n    try:\n        from .b import c\n    except ImportError:\n        pass\nclass K:\n    import d\n";
    let fp = extract(Lang::Python, src.as_bytes());
    assert_eq!(
        imports(&fp),
        [
            r#"2 Namespace 0 "a" [] in f"#,
            r#"4 Named 1 "b" [c] in f"#,
            r#"8 Namespace 0 "d" [] in K"#,
        ]
    );
}

#[test]
fn metadata_strings_and_type_parameter_names_are_not_type_uses() {
    let src = "class Box[T: Comparable, U: (A, B)]: pass\ndef f(x: Annotated[int, \"units\"], y: typing.Annotated[\"Fwd\", \"m\"]): pass\n";
    let fp = extract(Lang::Python, src.as_bytes());
    assert_eq!(
        refs(&fp),
        [
            r#"1:13 TypeUse ""|Comparable in Box"#,
            r#"2:9 TypeUse ""|Annotated in f"#,
            r#"2:19 TypeUse ""|int in f"#,
            r#"2:44 TypeUse "typing"|Annotated in f"#,
        ]
    );
    assert_positions(&fp, src);
}
