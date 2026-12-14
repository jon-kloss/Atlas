//! Rust type bindings (story #305) against a hand-written list.

use atlas_core::{BindingKind, Lang};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

fn extract(src: &str, refs: bool) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = refs;
    extract_file(&mut ctx, Lang::Rust, src.as_bytes())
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

fn check(src: &str, want: &[Row]) {
    let fp = extract(src, true);
    let got = rows(&fp);
    let want: Vec<_> = want
        .iter()
        .map(|&(s, n, q, t, l, k)| (s.into(), n.into(), q.into(), t.into(), l, k))
        .collect();
    assert_eq!(got, want);
}

use BindingKind::{
    Constructed as C, Field as F, Local as L, Param as P, Return as R, ReturnTry as RT,
};

#[test]
fn parameters_locals_and_self() {
    let src = "\
struct S { cache: Cache, other: &'static a::Other<u8>, list: Vec<u8>, b: Box<dyn Store>, o: Option<Arc<Inner>> }
struct T(Foo, (u8, u8));
enum E { V { x: Foo } }
impl S {
    fn f(&self, x: Foo, y: &mut b::Bar, z: impl Show, (p, q): (u8, u8)) {
        let a: Thing = make();
        let b = Foo::new(1);
        let c = c::Foo::new();
        let d = Foo { x: 1 };
        let e = Self::new();
        let g = helper();
        let mut h = module::new();
        for i in 0..3 {}
        if let Some(j) = None {}
        match a { Thing { k, l: m } => {}, _ => {} }
        let cl = |n, o: Foo| n;
    }
}
";
    check(
        src,
        &[
            ("S", "cache", "", "Cache", 1, F),
            ("S", "other", "a", "Other", 1, F),
            ("S", "list", "", "Vec", 1, F),
            ("S", "b", "", "Store", 1, F),
            ("S", "o", "", "Inner", 1, F),
            ("T", "0", "", "Foo", 2, F),
            ("T", "1", "", "", 2, F),
            ("S::f", "self", "", "S", 5, P),
            ("S::f", "x", "", "Foo", 5, P),
            ("S::f", "y", "b", "Bar", 5, P),
            ("S::f", "z", "", "Show", 5, P),
            ("S::f", "p", "", "", 5, P),
            ("S::f", "q", "", "", 5, P),
            ("S::f", "a", "", "Thing", 6, L),
            ("S::f", "b", "", "Foo", 7, C),
            ("S::f", "c", "c", "Foo", 8, C),
            ("S::f", "d", "", "Foo", 9, C),
            ("S::f", "e", "", "S", 10, C),
            ("S::f", "g", "", "", 11, L),
            ("S::f", "h", "", "", 12, L),
            ("S::f", "i", "", "", 13, L),
            ("S::f", "j", "", "", 14, L),
            ("S::f", "k", "", "", 15, L),
            ("S::f", "m", "", "", 15, L),
            ("S::f", "cl", "", "", 16, L),
            ("S::f", "n", "", "", 16, P),
            ("S::f", "o", "", "Foo", 16, P),
            // The end of the closure: `o` is unknown after it.
            ("S::f", "o", "", "", 16, L),
        ],
    );
}

#[test]
fn generics_traits_and_trait_impls() {
    let src = "\
trait Shape { fn area(&self) -> u32 { self.side() } fn side(&self) -> u32; }
impl<T: Shape> Holder<T> {
    fn one<U: Shape + Send, W, V>(u: U, t: T, w: W, v: V) where W: Shape, V: Shape + Other {}
}
impl Shape for Sq { fn side(self: Box<Self>) -> u32 { 1 } }
fn free<A: Fn(u8)>(a: A, s: &dyn Shape) {}
";
    check(
        src,
        &[
            ("Shape::area", "self", "", "Shape", 1, P),
            ("Holder::one", "u", "", "Shape", 3, P),
            ("Holder::one", "t", "", "Shape", 3, P),
            ("Holder::one", "w", "", "Shape", 3, P),
            ("Holder::one", "v", "", "", 3, P),
            ("<Sq as Shape>::side", "self", "", "Sq", 5, P),
            ("free", "a", "", "", 6, P),
            ("free", "s", "", "Shape", 6, P),
        ],
    );
}

#[test]
fn typed_locals_hold_after_their_statement_and_block() {
    let src = "\
fn f(x: Bar) {
    let y: Foo = x
        .make();
    if true {
        let x: Foo = y;
    }
}
";
    check(
        src,
        &[
            ("f", "x", "", "Bar", 1, P),
            // The statement's last line.
            ("f", "y", "", "Foo", 3, L),
            ("f", "x", "", "Foo", 5, L),
            // The end of the `if` block.
            ("f", "x", "", "", 6, L),
        ],
    );
}

#[test]
fn return_types() {
    let src = "\
struct B;
impl B {
    fn a(&mut self) -> &mut Self { self }
    fn b(self) -> Self { self }
    fn c(&self) -> Box<x::C<u8>> { todo!() }
    fn d(&self) -> Option<&D> { None }
    fn e(&self) -> anyhow::Result<io::E> { todo!() }
    fn f(&self) -> Result<Option<F>, G> { todo!() }
    fn g(&self) -> Vec<u8> { todo!() }
    fn h(&self) -> (u8, u8) { todo!() }
    fn i(&self) {}
    fn j<T: Show>(&self) -> T { todo!() }
}
trait Tr {
    fn k(&self) -> Self;
    fn l(&self) -> Option<Self> where Self: Sized { None }
}
";
    let fp = extract(src, true);
    let got: Vec<_> = rows(&fp)
        .into_iter()
        .filter(|r| matches!(r.5, R | RT))
        .collect();
    let want: Vec<(String, String, String, String, u32, BindingKind)> = [
        ("B::a", "a", "", "B", 3, R),
        ("B::b", "b", "", "B", 4, R),
        ("B::c", "c", "x", "C", 5, R),
        ("B::d", "d", "", "D", 6, RT),
        ("B::e", "e", "io", "E", 7, RT),
        ("B::f", "f", "", "Option", 8, RT),
        ("B::g", "g", "", "Vec", 9, R),
        ("B::j", "j", "", "Show", 12, R),
        ("Tr::k", "k", "", "Tr", 15, R),
        ("Tr::l", "l", "", "Tr", 16, RT),
    ]
    .iter()
    .map(|&(s, n, q, t, l, k)| (s.into(), n.into(), q.into(), t.into(), l, k))
    .collect();
    assert_eq!(got, want);
}

#[test]
fn bindings_need_references_on() {
    let src = "fn f(x: Foo) { let y = Foo::new(); }\n";
    assert!(extract(src, false).refs.bindings.is_empty());
    assert_eq!(extract(src, true).refs.bindings.len(), 2);
}

#[test]
fn other_languages_have_none_yet() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = true;
    let fp = extract_file(
        &mut ctx,
        Lang::C,
        b"void f(struct foo *x) { struct foo y; }\n",
    );
    assert!(fp.refs.bindings.is_empty());
}
