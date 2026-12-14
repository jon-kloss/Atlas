//! Cyclomatic complexity (#426): hand-counted values per language.

use atlas_core::Lang;
use atlas_parse::FileParse;

mod common;

fn run(lang: Lang, src: &str) -> FileParse {
    common::extract(lang, src.as_bytes())
}

/// The complexity of the symbol with this qualified name.
fn of(fp: &FileParse, q: &str) -> u32 {
    fp.symbols
        .iter()
        .find(|s| s.qualified == q)
        .unwrap_or_else(|| {
            panic!(
                "no symbol {q}: {:?}",
                fp.symbols.iter().map(|s| &s.qualified).collect::<Vec<_>>()
            )
        })
        .complexity
}

#[test]
fn rust_counts_each_decision_point() {
    let fp = run(
        Lang::Rust,
        r#"
fn plain() {}

fn branches(a: i32, b: bool) -> i32 {
    if a > 0 && b {            // if, &&           -> +2
        1
    } else if a < 0 || !b {    // if, ||           -> +2
        2
    } else {
        3
    }
}

fn loops(v: &[i32]) {
    for x in v {               // for             -> +1
        while *x > 0 {}        // while           -> +1
    }
    loop { break; }            // loop            -> +1
}

fn matcher(n: u8) -> u8 {
    match n {
        0 => 1,                // first arm is free
        1 => 2,                // +1
        2 | 3 => 3,            // +1
        _ => 4,                // +1
    }
}

fn single(n: u8) -> u8 {
    match n { _ => 0 }         // one arm: free
}

fn closure_counts_for_parent(v: Vec<i32>) -> Vec<i32> {
    v.into_iter().filter(|x| *x > 0 && *x < 9).collect()   // && in closure -> +1
}

fn empty_closure() {
    let f = || 1;              // `||` of an empty parameter list is not an operator
    let _ = f;
}

fn not_counted(r: Result<u8, ()>) -> Result<u8, ()> {
    let v = r?;                // ? is not counted
    Ok(v)
}

fn let_chain(a: Option<u8>, b: Option<u8>) -> u8 {
    if let Some(x) = a && let Some(y) = b {   // if, && -> +2
        x + y
    } else {
        0
    }
}

struct S;
impl S {
    fn method(&self, a: bool) -> u8 {
        if a { 1 } else { 0 }  // +1
    }
}

fn outer() {
    fn inner(a: bool) -> u8 {
        if a { 1 } else { 0 }  // belongs to inner
    }
    let _ = inner;
}

static TOP: u8 = if true { 1 } else { 2 };  // outside every function: file only
"#,
    );
    assert_eq!(of(&fp, "plain"), 1);
    assert_eq!(of(&fp, "branches"), 5);
    assert_eq!(of(&fp, "loops"), 4);
    assert_eq!(of(&fp, "matcher"), 4);
    assert_eq!(of(&fp, "single"), 1);
    assert_eq!(of(&fp, "closure_counts_for_parent"), 2);
    assert_eq!(of(&fp, "empty_closure"), 1);
    assert_eq!(of(&fp, "not_counted"), 1);
    assert_eq!(of(&fp, "let_chain"), 3);
    assert_eq!(of(&fp, "S::method"), 2);
    assert_eq!(of(&fp, "outer"), 1);
    assert_eq!(of(&fp, "outer::inner"), 2);
    let sum: u32 = fp.symbols.iter().map(|s| s.complexity).sum();
    assert_eq!(fp.complexity, Some(sum + 1));
    // Not a function: no value.
    assert_eq!(of(&fp, "S"), 0);
}

#[test]
fn typescript_counts_each_decision_point() {
    let src = r#"
function plain() {}

function branches(a: number, b: boolean) {
  if (a > 0 && b) {            // if, &&
    return 1;
  } else if (a < 0 || !b) {    // if, ||
    return 2;
  }
  return a ?? 3;               // ??
}

function loops(v: number[]) {
  for (let i = 0; i < 3; i++) {}   // for
  for (const k in v) {}            // for in
  for (const x of v) {}            // for of
  while (v.length) { v.pop(); }    // while
  do { v.pop(); } while (v.length); // do
}

function switcher(n: number) {
  switch (n) {
    case 0:                    // first arm free
      return 1;
    case 1:                    // +1
      return 2;
    default:                   // +1
      return 3;
  }
}

function tryer() {
  try { plain(); } catch (e) { plain(); } finally { plain(); }   // catch
}

function ternary(a: boolean) {
  return a ? 1 : 2;            // conditional
}

function assign(a: number | null) {
  a ??= 1;                     // ??=
  a ||= 2;                     // ||=
  a &&= 3;                     // &&=
  return a;
}

const arrow = (a: boolean) => (a ? 1 : 2);   // arrow symbol: 1 + ternary

class K {
  m(a: boolean) {
    return a && true;          // &&
  }
}

function withLambda(v: number[]) {
  return v.filter((x) => x > 0 && x < 9);   // && inside the arrow counts here
}
"#;
    for lang in [Lang::TypeScript, Lang::Tsx] {
        let fp = run(lang, src);
        assert_eq!(of(&fp, "plain"), 1, "{lang:?}");
        assert_eq!(of(&fp, "branches"), 6, "{lang:?}");
        assert_eq!(of(&fp, "loops"), 6, "{lang:?}");
        assert_eq!(of(&fp, "switcher"), 3, "{lang:?}");
        assert_eq!(of(&fp, "tryer"), 2, "{lang:?}");
        assert_eq!(of(&fp, "ternary"), 2, "{lang:?}");
        assert_eq!(of(&fp, "assign"), 4, "{lang:?}");
        assert_eq!(of(&fp, "arrow"), 2, "{lang:?}");
        assert_eq!(of(&fp, "K.m"), 2, "{lang:?}");
        assert_eq!(of(&fp, "withLambda"), 2, "{lang:?}");
        assert!(fp.complexity.is_some());
    }
}

#[test]
fn javascript_counts_each_decision_point() {
    let fp = run(
        Lang::JavaScript,
        r#"
function branches(a, b) {
  if (a && b) { return 1; }      // if, &&
  return a ? 1 : 2;              // conditional
}
function sw(n) {
  switch (n) { case 1: return 1; case 2: return 2; default: return 3; }
}
function tc() { try { branches(); } catch (e) {} }
"#,
    );
    assert_eq!(of(&fp, "branches"), 4);
    assert_eq!(of(&fp, "sw"), 3);
    assert_eq!(of(&fp, "tc"), 2);
}

#[test]
fn python_counts_each_decision_point() {
    let fp = run(
        Lang::Python,
        r#"
def plain():
    pass


def branches(a, b):
    if a and b:            # if, and
        return 1
    elif a or b:           # elif, or
        return 2
    return 3


def loops(v):
    for x in v:            # for
        pass
    while v:               # while
        v.pop()


def tryer():
    try:
        plain()
    except ValueError:     # except
        pass
    except KeyError:       # except
        pass


def ternary(a):
    return 1 if a else 2   # conditional


def comp(v):
    return [x for x in v if x > 0]   # for clause, if clause


def matcher(n):
    match n:
        case 0:            # first free
            return 0
        case 1:            # +1
            return 1
        case _:            # +1
            return 2


def lam(v):
    return sorted(v, key=lambda x: x and 1)   # `and` in lambda counts here


class C:
    def method(self, a):
        if a:              # +1
            return 1
        return 0

    x = 1 if True else 2   # class body: file only
"#,
    );
    assert_eq!(of(&fp, "plain"), 1);
    assert_eq!(of(&fp, "branches"), 5);
    assert_eq!(of(&fp, "loops"), 3);
    assert_eq!(of(&fp, "tryer"), 3);
    assert_eq!(of(&fp, "ternary"), 2);
    assert_eq!(of(&fp, "comp"), 3);
    assert_eq!(of(&fp, "matcher"), 3);
    assert_eq!(of(&fp, "lam"), 2);
    assert_eq!(of(&fp, "C.method"), 2);
    let sum: u32 = fp.symbols.iter().map(|s| s.complexity).sum();
    assert_eq!(fp.complexity, Some(sum + 1));
}

#[test]
fn a_file_without_functions_or_decisions_is_zero_and_c_is_not_measured() {
    let fp = run(Lang::Rust, "const A: u8 = 1;\nstruct S;\n");
    assert_eq!(fp.complexity, Some(0));
    assert!(fp.symbols.iter().all(|s| s.complexity == 0));
    let c = run(Lang::C, "int f(int a) { if (a) { return 1; } return 0; }\n");
    assert_eq!(c.complexity, None);
}

#[test]
fn comments_between_arms_do_not_hide_the_first_arm() {
    let fp = run(
        Lang::Rust,
        "fn f(n: u8) -> u8 {\n    match n {\n        // one\n        0 => 1,\n        // two\n        _ => 2,\n    }\n}\n",
    );
    assert_eq!(of(&fp, "f"), 2);
}

#[test]
fn attributes_decorators_and_exports_do_not_hide_a_function() {
    let rs = run(
        Lang::Rust,
        "#[inline]\npub fn f(a: bool) -> u8 { if a { 1 } else { 0 } }\n",
    );
    assert_eq!(of(&rs, "f"), 2);
    let ts = run(
        Lang::TypeScript,
        "export function g(a: boolean) { return a ? 1 : 2; }\nexport default class K { @dec() m(a: boolean) { return a && 1; } }\n",
    );
    assert_eq!(of(&ts, "g"), 2);
    assert_eq!(of(&ts, "K.m"), 2);
    let py = run(Lang::Python, "@deco\ndef h(a):\n    return 1 if a else 2\n");
    assert_eq!(of(&py, "h"), 2);
}
