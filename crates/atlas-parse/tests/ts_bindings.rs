//! TypeScript and JavaScript type bindings (story #406) against a
//! hand-written list.

use atlas_core::{BindingKind, Lang};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

fn extract(lang: Lang, src: &str) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = true;
    extract_file(&mut ctx, lang, src.as_bytes())
}

/// (scope, name, type path, type, line, kind) per binding.
fn rows(fp: &FileParse) -> Vec<(String, String, String, String, u32, BindingKind)> {
    fp.refs
        .bindings
        .iter()
        .map(|b| {
            (
                b.scope
                    .map_or("-".to_owned(), |i| fp.symbols[i as usize].qualified.clone()),
                b.name.clone(),
                b.type_qualifier.clone(),
                b.type_name.clone(),
                b.line,
                b.kind,
            )
        })
        .collect()
}

type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    u32,
    BindingKind,
);

fn check(lang: Lang, src: &str, want: &[Row]) {
    let got = rows(&extract(lang, src));
    let want: Vec<_> = want
        .iter()
        .map(|&(s, n, q, t, l, k)| (s.into(), n.into(), q.into(), t.into(), l, k))
        .collect();
    assert_eq!(got, want);
}

use BindingKind::{Constructed as C, Field as F, Local as L, Param as P, Return as R};

#[test]
fn typescript_classes_parameters_locals_and_returns() {
    let src = "\
class A extends B {
  scene: Scene;
  store = new Store();
  constructor(private readonly history: History, x?: a.Foo<T>) {}
  m(y: number, {z}: Q, w: Foo | undefined, u: Foo | Bar): Promise<Foo> {
    const k: K = make();
    let n = new ns.N<T>();
    if (k) {
      const inner = new Inner();
    }
    for (const q of qs) {}
    const f = function () {};
    items.map((e: El) => e);
  }
}
interface I { p: Pp; m(): Ret; }
const top = new Top();
export function g(cb: () => void): Out { try {} catch (err) {} }
";
    for lang in [Lang::TypeScript, Lang::Tsx] {
        check(
            lang,
            src,
            &[
                // `this` is the class; a parameter property is a field too.
                ("A", "this", "", "A", 1, P),
                ("A", "history", "", "History", 4, F),
                ("A", "scene", "", "Scene", 2, F),
                ("A", "store", "", "Store", 3, F),
                ("A.constructor", "history", "", "History", 4, P),
                ("A.constructor", "x", "a", "Foo", 4, P),
                // The body mark: the parameters before it are the
                // function's own.
                ("A.constructor", "", "", "", 4, P),
                // Typed parameters end after their function.
                ("A.constructor", "history", "", "", 5, L),
                ("A.constructor", "x", "", "", 5, L),
                // Keyword types, patterns and unions of two are untyped;
                // `T | undefined` is `T`.
                ("A.m", "y", "", "", 5, P),
                ("A.m", "z", "", "", 5, P),
                ("A.m", "w", "", "Foo", 5, P),
                ("A.m", "u", "", "", 5, P),
                ("A.m", "m", "", "Promise", 5, R),
                ("A.m", "", "", "", 5, P),
                ("A.m", "k", "", "K", 6, L),
                ("A.m", "n", "ns", "N", 7, C),
                // A block-scoped local ends after its block.
                ("A.m", "inner", "", "Inner", 9, C),
                ("A.m", "inner", "", "", 11, L),
                ("A.m", "q", "", "", 11, L),
                // A function expression's own `this`, then the class again.
                ("A.m", "this", "", "", 12, P),
                ("A.m", "", "", "", 12, P),
                ("A.m", "this", "", "A", 13, P),
                // A declaration's binding sits just after its statement.
                ("A.m", "f", "", "", 12, L),
                // A callback's typed parameter ends after the callback.
                ("A.m", "e", "", "El", 13, P),
                ("A.m", "e", "", "", 14, L),
                ("A.m", "", "", "", 13, P),
                ("A.m", "w", "", "", 15, L),
                ("I", "p", "", "Pp", 16, F),
                ("I.m", "m", "", "Ret", 16, R),
                // A top-level declaration takes the file's scope.
                ("-", "top", "", "Top", 17, C),
                ("g", "cb", "", "", 18, P),
                ("g", "g", "", "Out", 18, R),
                ("g", "", "", "", 18, P),
                ("g", "err", "", "", 18, L),
            ],
        );
    }
}

#[test]
fn javascript_new_and_this_only() {
    let src = "\
class J {
  box = new Box();
  go(a, b = 1) { const x = new X(); const y = make(); }
}
";
    check(
        Lang::JavaScript,
        src,
        &[
            ("J", "this", "", "J", 1, P),
            ("J", "box", "", "Box", 2, F),
            ("J.go", "a", "", "", 3, P),
            ("J.go", "b", "", "", 3, P),
            ("J.go", "", "", "", 3, P),
            ("J.go", "x", "", "X", 3, C),
            ("J.go", "y", "", "", 3, L),
        ],
    );
}

#[test]
fn lower_case_new_and_nested_functions() {
    // `new factory()` is not taken for a type; a nested function
    // declaration has its own, untyped `this`.
    let src = "\
class K {
  run() {
    const v = new factory();
    function inner() {}
  }
}
";
    check(
        Lang::TypeScript,
        src,
        &[
            ("K", "this", "", "K", 1, P),
            ("K.run", "", "", "", 2, P),
            ("K.run", "v", "", "", 3, L),
            ("K.run.inner", "this", "", "", 4, P),
            ("K.run.inner", "", "", "", 4, P),
        ],
    );
}

#[test]
fn a_declaration_at_the_first_byte_is_top_level() {
    check(
        Lang::TypeScript,
        "const store = new Store();\nexport const other: Store = make();\n",
        &[
            ("-", "store", "", "Store", 1, C),
            ("-", "other", "", "Store", 2, L),
        ],
    );
}

/// Story #419: fields of a type alias of an object type, and indexed
/// access types.
#[test]
fn type_alias_fields_and_indexed_access() {
    let src = "\
type A = {
  scene: App[\"scene\"];
  deep?: ns.App<T>['a']['b'] | null;
  run: App[\"run\"];
  plain: Scene;
  either: App[\"a\" | \"b\"];
  num: App[0];
  dashed: App[\"a-b\"];
  nested: { inner: Foo };
};
type B = Readonly<{ x: Foo }>;
function f(p: App[\"scene\"]): App[\"x\"] {}
";
    check(
        Lang::TypeScript,
        src,
        &[
            ("A", "scene", "App", "[scene]", 2, F),
            ("A", "deep", "ns.App", "[a][b]", 3, F),
            ("A", "run", "App", "[run]", 4, F),
            ("A", "plain", "", "Scene", 5, F),
            ("A", "either", "", "", 6, F),
            ("A", "num", "", "", 7, F),
            ("A", "dashed", "", "", 8, F),
            ("A", "nested", "", "", 9, F),
            ("f", "p", "App", "[scene]", 12, P),
            ("f", "f", "App", "[x]", 12, R),
            ("f", "", "", "", 12, P),
            ("f", "p", "", "", 13, L),
        ],
    );
}
