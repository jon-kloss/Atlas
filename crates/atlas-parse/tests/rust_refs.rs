//! Rust imports and references against a hand-written list
//! (`tests/fixtures/rust/refs.rs`), and the cases around it: scopes, syntax
//! errors, invalid UTF-8, macros, the switch that turns references off.

use atlas_core::{ImportForm, Lang, RefKind};
use atlas_parse::{FileParse, Queries, ThreadCtx, extract_file};

const FIXTURE: &[u8] = include_bytes!("fixtures/rust/refs.rs");

fn extract(src: &[u8], refs: bool) -> FileParse {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = refs;
    extract_file(&mut ctx, Lang::Rust, src)
}

/// The qualified name of a record's scope, `-` at top level.
fn scope(fp: &FileParse, s: Option<u32>) -> String {
    s.map_or("-".to_owned(), |i| fp.symbols[i as usize].qualified.clone())
}

type RefRow = (RefKind, &'static str, &'static str, u32, u32, &'static str);

fn refs_of(fp: &FileParse) -> Vec<(RefKind, String, String, u32, u32, String)> {
    fp.refs
        .refs
        .iter()
        .map(|r| {
            (
                r.kind,
                r.qualifier.clone(),
                r.name.clone(),
                r.line,
                r.col,
                scope(fp, r.scope),
            )
        })
        .collect()
}

fn owned(rows: &[RefRow]) -> Vec<(RefKind, String, String, u32, u32, String)> {
    rows.iter()
        .map(|&(k, q, n, l, c, s)| (k, q.into(), n.into(), l, c, s.into()))
        .collect()
}

fn imports_of(fp: &FileParse) -> Vec<(ImportForm, String, String, u32, String)> {
    fp.refs
        .imports
        .iter()
        .map(|i| {
            let names: Vec<String> = i
                .names
                .iter()
                .map(|n| match &n.alias {
                    Some(a) => format!("{} as {a}", n.name),
                    None => n.name.clone(),
                })
                .collect();
            assert_eq!(i.level, 0);
            (
                i.form,
                i.module.clone(),
                names.join(","),
                i.line,
                scope(fp, i.scope),
            )
        })
        .collect()
}

#[test]
fn fixture_imports() {
    use ImportForm::*;
    let fp = extract(FIXTURE, true);
    let want: Vec<(ImportForm, String, String, u32, String)> = [
        (Named, "std::collections", "HashMap", 2, "-"),
        (Named, "std", "io", 3, "-"),
        (Named, "std::io", "Write as _", 3, "-"),
        (Named, "crate::a", "b", 4, "-"),
        (Named, "crate::a::c", "d", 4, "-"),
        (Named, "crate::a::c", "e as f", 4, "-"),
        (Glob, "crate::a", "", 4, "-"),
        (ReExport, "super::g", "h", 5, "-"),
        (ReExport, "k", "", 6, "-"),
        (ModDecl, "m", "", 7, "-"),
        (Named, "", "alloc as heap", 9, "-"),
        (Named, "std", "fmt", 31, "free"),
    ]
    .iter()
    .map(|&(f, m, n, l, s)| (f, m.into(), n.into(), l, s.into()))
    .collect();
    assert_eq!(imports_of(&fp), want);
}

#[test]
fn fixture_references() {
    use RefKind::*;
    let fp = extract(FIXTURE, true);
    let want = owned(&[
        // Field types; `T` is the struct's own parameter.
        (TypeUse, "", "HashMap", 13, 9, "Point"),
        (TypeUse, "", "String", 13, 17, "Point"),
        // Supertraits: the qualifier is the trait's path.
        (Inherit, "fmt", "Debug", 16, 18, "Shape"),
        (Inherit, "", "Clone", 16, 26, "Shape"),
        // `impl<T: Copy> Shape for Point<T>`: the implementing type is the
        // qualifier, without its generic arguments.
        (TypeUse, "", "Copy", 18, 8, "-"),
        (Inherit, "Point", "Shape", 18, 14, "-"),
        (TypeUse, "", "Point", 18, 24, "-"),
        (TypeUse, "", "Point", 20, 8, "-"),
        // Inside the method: scope is the method, not the impl's type.
        (TypeUse, "", "Point", 22, 16, "Point::new"),
        (Call, "HashMap", "new", 22, 41, "Point::new"),
        (Call, "p", "helper", 23, 10, "Point::new"),
        (Call, "io", "stdout", 23, 27, "Point::new"),
        (Call, "self", "free", 24, 14, "Point::new"),
        // A call in a macro's arguments, read as written (SDD 21).
        (Call, "", "hidden", 25, 23, "Point::new"),
        // `Self` and `T` are not type uses.
        (TypeUse, "", "Option", 30, 19, "free"),
        (TypeUse, "", "Box", 30, 26, "free"),
        (TypeUse, "", "Write", 30, 34, "free"),
        (Call, "fmt", "format", 32, 17, "free"),
    ]);
    assert_eq!(refs_of(&fp), want);
    assert_eq!(fp.macro_invocations, 2, "println! and format_args!");
    // Symbols are what they were without references.
    assert_eq!(fp.symbols, extract(FIXTURE, false).symbols);
}

#[test]
fn references_are_off_by_default() {
    // `ThreadCtx::new` leaves references off: no records, and the macro
    // count, which only the references query sets, stays 0 although the
    // fixture has two invocations, so the query did not run.
    let q0 = Queries::new().unwrap();
    assert!(!ThreadCtx::new(&q0).refs);
    let fp = extract(FIXTURE, false);
    assert!(fp.refs.imports.is_empty() && fp.refs.refs.is_empty());
    assert_eq!(fp.macro_invocations, 0);
    assert_eq!(extract(FIXTURE, true).macro_invocations, 2);
    let q = Queries::new().unwrap();
    assert_ne!(
        q.fingerprint(Lang::Rust),
        q.fingerprint_with_refs(Lang::Rust)
    );
    assert!(q.extracts_refs(Lang::Rust));
}

#[test]
fn macro_arguments_are_read_as_written() {
    use RefKind::{Call, TypeUse};
    let src = br#"macro_rules! m {
    ($x:expr) => { $crate::a::f($x); $x.g(); helper() };
}
fn run(err: E) {
    anyhow::bail!(suggest(multi(err.to_string())));
    log!("{}", crate::msg::stderr(x.y(z)?.w::<T>(1)));
    assert!(inner!(q(2)) == Kind::Unit, "{}", CONST.len());
    let _ = vec![Foo { a: 1 }, b as Bar, Vec::<u8>::new()];
    check!(|v: &HashMap<Key, Val>| v.len() > MAX);
}
"#;
    let fp = extract(src, true);
    let want = owned(&[
        // `macro_rules!` bodies: `$crate` is written `crate`; `$x` is no
        // name, but a call on it is a method call.
        (Call, "crate::a", "f", 2, 30, "-"),
        (Call, "$x", "g", 2, 40, "-"),
        (Call, "", "helper", 2, 45, "-"),
        (TypeUse, "", "E", 4, 12, "run"),
        // Nested calls, method calls with the receiver as written.
        (Call, "", "suggest", 5, 18, "run"),
        (Call, "", "multi", 5, 26, "run"),
        (Call, "err", "to_string", 5, 36, "run"),
        (Call, "crate::msg", "stderr", 6, 27, "run"),
        (Call, "x", "y", 6, 36, "run"),
        (Call, "x.y()?", "w", 6, 42, "run"),
        // A macro inside the arguments is read too; its name is not a
        // reference. `Kind::Unit` is a value, `CONST` not a type.
        (Call, "", "q", 7, 19, "run"),
        (Call, "CONST", "len", 7, 52, "run"),
        // Type positions: struct expression, `as`, `:`, `&`, `<`, and `,`
        // inside angle brackets. A turbofish is left out of the qualifier.
        (TypeUse, "", "Foo", 8, 17, "run"),
        (TypeUse, "", "Bar", 8, 36, "run"),
        (Call, "Vec", "new", 8, 52, "run"),
        (TypeUse, "", "HashMap", 9, 16, "run"),
        (TypeUse, "", "Key", 9, 24, "run"),
        (TypeUse, "", "Val", 9, 29, "run"),
        (Call, "v", "len", 9, 37, "run"),
    ]);
    assert_eq!(refs_of(&fp), want);
    assert_eq!(
        fp.macro_invocations, 5,
        "the macro_rules! definition is not counted"
    );
}

#[test]
fn macro_arguments_skip_definitions_values_and_generics() {
    use RefKind::{Call, TypeUse};
    let src = br#"cfg_rt! {
    pub fn spawn(t: Task) -> Handle { run() }
    struct Wrap { k: Kind }
    impl Display for Wrap {}
}
fn f<Key: Hash>() {
    check!(|k: &Key| x == Foo { kind: Kind::Unit, next: None }, &Kind::Unit);
}
"#;
    let fp = extract(src, true);
    let want = owned(&[
        // `spawn` and `struct Wrap` are defined, not used; `Display` is the
        // trait of an `impl`; the implementing type is a type use.
        (TypeUse, "", "Task", 2, 20, "-"),
        (TypeUse, "", "Handle", 2, 29, "-"),
        (Call, "", "run", 2, 38, "-"),
        (TypeUse, "", "Kind", 3, 21, "-"),
        (TypeUse, "", "Wrap", 4, 21, "-"),
        (TypeUse, "", "Hash", 6, 10, "f"),
        // `Key` is the function's generic parameter; `Kind::Unit` and
        // `None` are values.
        (TypeUse, "", "Foo", 7, 26, "f"),
    ]);
    assert_eq!(refs_of(&fp), want);
}

#[test]
fn deep_macro_nesting_and_long_chains() {
    // Nesting just under the parser's cap is read, without recursion.
    let depth = atlas_parse::MAX_NESTING - 10;
    let mut src = b"fn f() { m!".to_vec();
    src.extend(std::iter::repeat_n(b'(', depth));
    src.extend_from_slice(b"g()");
    src.extend(std::iter::repeat_n(b')', depth));
    src.extend_from_slice(b"; }\n");
    let fp = extract(&src, true);
    assert!(
        fp.refs.refs.iter().any(|r| r.name == "g"),
        "{:?}",
        fp.outcome
    );
    // A chain longer than the cap is cut at the end and says so.
    let mut chain = String::from("fn f() { m!(b");
    for i in 0..2000 {
        chain.push_str(&format!(".a{i}()"));
    }
    chain.push_str("); }\n");
    let fp = extract(chain.as_bytes(), true);
    let last = fp.refs.refs.iter().find(|r| r.name == "a1999").unwrap();
    assert!(last.qualifier.ends_with("..."), "{}", last.qualifier);
    assert!(
        last.qualifier.starts_with("b.a0().a1()"),
        "{}",
        last.qualifier
    );
    assert!(last.qualifier.len() <= atlas_core::refs::MAX_QUALIFIER_BYTES);
}

#[test]
fn call_forms() {
    use RefKind::{Call, TypeUse};
    let src = b"fn f() {\n    g::<u8>();\n    a::b::<T>::c();\n    x.y.z::<u8>();\n    ::top();\n    self.cache\n        .get(1);\n    (h)();\n}\n";
    let fp = extract(src, true);
    let want = owned(&[
        (Call, "", "g", 2, 4, "f"),
        // A turbofish argument is a type use.
        (TypeUse, "", "T", 3, 11, "f"),
        (Call, "a::b::<T>", "c", 3, 15, "f"),
        (Call, "x.y", "z", 4, 8, "f"),
        (Call, "", "top", 5, 6, "f"),
        (Call, "self.cache", "get", 7, 9, "f"),
    ]);
    assert_eq!(refs_of(&fp), want);
}

#[test]
fn type_forms() {
    use RefKind::TypeUse;
    let src = b"fn f<'a, T: Into<U>, U>(v: &'a [T]) -> Result<a::B, E> where T: c::D<Self> {\n    let s: S = S { k: 1 } as S;\n    match v { W { .. } => {} }\n}\n";
    let fp = extract(src, true);
    let want = owned(&[
        (TypeUse, "", "Into", 1, 12, "f"),
        (TypeUse, "", "Result", 1, 39, "f"),
        (TypeUse, "a", "B", 1, 49, "f"),
        (TypeUse, "", "E", 1, 52, "f"),
        (TypeUse, "c", "D", 1, 67, "f"),
        (TypeUse, "", "S", 2, 11, "f"),
        (TypeUse, "", "S", 2, 15, "f"),
        (TypeUse, "", "S", 2, 29, "f"),
        (TypeUse, "", "W", 3, 14, "f"),
    ]);
    assert_eq!(refs_of(&fp), want);
}

#[test]
fn inherit_forms() {
    use RefKind::{Inherit, TypeUse};
    let src = b"impl fmt::Display for a::Foo {}\nimpl<T> From<Bar> for Baz<T> {}\nimpl Tr for &Q {}\ntrait A: b::C<D> + ?Sized + 'static {}\n";
    let fp = extract(src, true);
    let want = owned(&[
        (Inherit, "a::Foo", "Display", 1, 10, "-"),
        (TypeUse, "a", "Foo", 1, 25, "-"),
        (Inherit, "Baz", "From", 2, 8, "-"),
        (TypeUse, "", "Bar", 2, 13, "-"),
        (TypeUse, "", "Baz", 2, 22, "-"),
        (Inherit, "&Q", "Tr", 3, 5, "-"),
        (TypeUse, "", "Q", 3, 13, "-"),
        (Inherit, "b", "C", 4, 12, "A"),
        (TypeUse, "", "D", 4, 14, "A"),
        (TypeUse, "", "Sized", 4, 20, "A"),
    ]);
    assert_eq!(refs_of(&fp), want);
}

#[test]
fn nested_scopes_and_top_level() {
    let src = b"const C: Kind = make();\nmod inner {\n    fn outer() {\n        fn local() { call(); }\n        other();\n    }\n}\n";
    let fp = extract(src, true);
    let rows: Vec<(String, String)> = fp
        .refs
        .refs
        .iter()
        .map(|r| (r.name.clone(), scope(&fp, r.scope)))
        .collect();
    let want: Vec<(String, String)> = [
        ("Kind", "C"),
        ("make", "C"),
        ("call", "inner::outer::local"),
        ("other", "inner::outer"),
    ]
    .iter()
    .map(|&(a, b)| (a.into(), b.into()))
    .collect();
    assert_eq!(rows, want);
    // A reference at file top level outside any symbol has no scope.
    let fp = extract(b"use a::b;\nstatic_assert!(x);\n", true);
    assert_eq!(fp.refs.imports[0].scope, None);
    assert_eq!(fp.macro_invocations, 1);
}

#[test]
fn syntax_errors_keep_what_parsed() {
    let src = b"use a::b;\nfn ok() { good(); }\nfn broken( {\n";
    let fp = extract(src, true);
    assert!(fp.outcome.error_nodes);
    assert_eq!(fp.refs.imports.len(), 1);
    assert!(fp.refs.refs.iter().any(|r| r.name == "good"));
}

#[test]
fn invalid_utf8_does_not_panic() {
    let mut src =
        b"use a::\xff\xfe;\nfn f() { g\xff(); x.\xc3(); }\nstruct S { a: T\xe2\x82 }\n".to_vec();
    let fp = extract(&src, true);
    for r in &fp.refs.refs {
        assert!(!r.name.is_empty() || r.qualifier.is_empty());
    }
    src.extend(std::iter::repeat_n(0xffu8, 10_000));
    let _ = extract(&src, true);
}

#[test]
fn call_qualifiers_write_arguments_as_empty_parentheses() {
    let src = b"fn f() {\n    b\n        .max_depth(self.max_depth)\n        .follow(g(1, |x| x.h()))?\n        .types(T::new(\"(\"))\n        .done();\n    Foo::new(1).bar();\n    v[0].baz();\n    m!(a).c();\n}\n";
    let fp = extract(src, true);
    let q = |name: &str| {
        fp.refs
            .refs
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.qualifier.clone())
            .unwrap()
    };
    assert_eq!(q("follow"), "b.max_depth()");
    assert_eq!(q("types"), "b.max_depth().follow()?");
    assert_eq!(q("done"), "b.max_depth().follow()?.types()");
    assert_eq!(q("bar"), "Foo::new()");
    assert_eq!(q("baz"), "v[0]");
    // A macro's token tree is not an argument list.
    assert_eq!(q("c"), "m!(a)");
    // Calls inside the arguments still have their own qualifiers.
    assert_eq!(q("h"), "x");
}

#[test]
fn long_qualifiers_are_capped() {
    let chain = ".b()\n    ".repeat(200);
    let src = format!("fn f() {{ a{chain}.end(); }}\n");
    let fp = extract(src.as_bytes(), true);
    let end = fp.refs.refs.iter().find(|r| r.name == "end").unwrap();
    assert!(end.qualifier.len() <= atlas_core::refs::MAX_QUALIFIER_BYTES);
    assert!(
        end.qualifier.starts_with("a.b().b().b()"),
        "{}",
        end.qualifier
    );
    // Multi-byte text at the cut stays valid UTF-8 and within the cap.
    let chain = "é".repeat(300);
    let src = format!("fn f() {{ {chain}.end(); }}\n");
    let fp = extract(src.as_bytes(), true);
    let end = fp.refs.refs.iter().find(|r| r.name == "end").unwrap();
    assert!(end.qualifier.len() <= atlas_core::refs::MAX_QUALIFIER_BYTES);
    let body = end.qualifier.strip_suffix("...").unwrap();
    assert!(body.chars().all(|c| c == 'é'), "{}", end.qualifier);
}

/// Review of #386: a long chain written one link per line is cut by its
/// length on one line, not in the source, and a cut qualifier ends in
/// `...`, never in a shorter whole chain.
#[test]
fn cut_call_qualifiers_are_marked() {
    use atlas_core::refs::MAX_QUALIFIER_BYTES;
    let links: String = (0..20)
        .map(|i| format!("\n                    .step_number_{i:02}(x)"))
        .collect();
    let src = format!("fn f() {{\n    b{links}\n        .last();\n}}\n");
    let fp = extract(src.as_bytes(), true);
    let q = |name: &str| {
        fp.refs
            .refs
            .iter()
            .find(|r| r.name == name)
            .map(|r| r.qualifier.clone())
            .unwrap()
    };
    // Indentation does not count: 13 links on one line fit the cap.
    let twelve: String = (0..12).map(|i| format!(".step_number_{i:02}()")).collect();
    assert_eq!(q("step_number_12"), format!("b{twelve}"));
    let last = q("last");
    assert!(last.len() <= MAX_QUALIFIER_BYTES, "{last}");
    assert!(last.ends_with("..."), "{last}");
    assert!(last.starts_with(&format!("b{twelve}")), "{last}");
    // A cut inside a multi-byte character keeps whole characters.
    let src = format!("fn f() {{ b{}.größe().end(); }}\n", ".x()".repeat(62));
    let fp = extract(src.as_bytes(), true);
    let end = &fp
        .refs
        .refs
        .iter()
        .find(|r| r.name == "end")
        .unwrap()
        .qualifier;
    assert!(end.ends_with("...") && !end.contains('\u{FFFD}'), "{end}");
}

#[test]
fn timeout_returns_no_references() {
    let q = Queries::new().unwrap();
    let mut ctx = ThreadCtx::new(&q);
    ctx.refs = true;
    ctx.timeout = std::time::Duration::ZERO;
    let fp = extract_file(&mut ctx, Lang::Rust, FIXTURE);
    assert!(fp.outcome.timed_out);
    assert!(fp.refs.refs.is_empty() && fp.refs.imports.is_empty());
    assert!(!fp.cacheable());
}

#[test]
fn re_export_needs_a_visibility_beyond_the_module() {
    use ImportForm::*;
    let src = b"pub(self) use a::b;\npub(in self) use a::c;\npub(super) use a::d;\npub extern crate e;\nextern crate f;\n";
    let forms: Vec<ImportForm> = extract(src, true)
        .refs
        .imports
        .iter()
        .map(|i| i.form)
        .collect();
    assert_eq!(forms, [Named, Named, ReExport, ReExport, Named]);
}

#[test]
fn qualifiers_keep_a_space_between_words_across_lines() {
    let src = b"fn f() {\n    (x as\n        Foo).bar();\n    a\n        .b()\n        .c();\n}\n";
    let fp = extract(src, true);
    let q: Vec<(&str, &str)> = fp
        .refs
        .refs
        .iter()
        .filter(|r| r.kind == RefKind::Call)
        .map(|r| (r.name.as_str(), r.qualifier.as_str()))
        .collect();
    assert_eq!(q, [("bar", "(x as Foo)"), ("b", "a"), ("c", "a.b()")]);
}

#[test]
fn generic_parameters_are_scoped_to_their_item() {
    // `T` is a parameter inside `f` only; the struct `T` use in `g` is kept.
    let src = b"fn f<T>(x: T) {}\nfn g(x: T) { fn h<U>(y: U, z: T) {} }\n";
    let fp = extract(src, true);
    let ts: Vec<(&str, u32)> = fp
        .refs
        .refs
        .iter()
        .map(|r| (r.name.as_str(), r.line))
        .collect();
    assert_eq!(ts, [("T", 2), ("T", 2)]);
}

/// Bug #395: inline modules with their lines, outermost first, also one
/// that holds only `use` items; a `mod a;` declaration is not one.
#[test]
fn inline_module_spans() {
    let src = b"mod decl;
pub mod sync {
    pub use a::B;
    mod atomic {
        pub use c::D;
    }
    pub use e::F;
}
fn f() {}
mod one { fn g() {} }
";
    let fp = extract(src, true);
    let spans: Vec<(&str, u32, u32)> = fp
        .refs
        .modules
        .iter()
        .map(|m| (m.name.as_str(), m.line, m.end_line))
        .collect();
    assert_eq!(spans, [("sync", 2, 8), ("atomic", 4, 6), ("one", 10, 10)]);
    use atlas_core::refs::module_path_at;
    let at = |l| module_path_at(&fp.refs.modules, l);
    assert_eq!(at(3), "sync");
    assert_eq!(at(5), "sync::atomic");
    assert_eq!(at(7), "sync");
    assert_eq!(at(9), "");
    assert!(extract(src, false).refs.modules.is_empty());
}

/// Bug #395: names written as values outside a call, and methods called on
/// a value, also in macro token trees; not plain or path calls, fields,
/// macro names, definitions, or a bare name a local of the file binds (a
/// path ending in one is kept).
#[test]
fn mentions() {
    let src = b"fn f(x: Opt) -> u32 {
    let a = helper;
    let b = x.map(Error::from_parse).map_or(0, is_valid);
    let v = [clone_waker, wake::<T>];
    let t = (first, m::second);
    let s = S { field: on_field, short };
    let c = |y| y.len();
    let k = drop_fn as fn();
    let r = &by_ref;
    let local = 1;
    consume(local, x, m::local);
    for item in all { consume(item) }
    cfg_y! { consume(local, item, macro_bare) }
    plain();
    a::path_call();
    x.field;
    vec![in_macro, m::in_macro_path];
    cfg_x! { let w = y.in_macro_method(1).unwrap_or_else(macro_arg); not_value(2); x.macro_field; }
    match b { 0 => arm_value, _ => other };
    assign = assigned;
    return back;
}
static VT: fn() = in_static;
const C: fn() = in_const;
#[cfg(unix)]
use imp_unix::alternative;
#[cfg(windows)]
use imp_windows::alternative;
#[cfg(unix)]
use sys_unix::wake_unix as do_wake;
#[cfg(windows)]
use sys_win::wake_win as do_wake;
fn uses_helper(v: V) { v.map(helper_fn); }
fn other(helper_fn: H, Wrapped(inner): W) { consume(helper_fn, inner); }
use one::bound_once;
mod inner {
    use two::bound_once;
}
";
    let fp = extract(src, true);
    assert_eq!(
        fp.refs.mentions,
        [
            "alternative",
            "arm_value",
            "assigned",
            "back",
            "by_ref",
            "clone_waker",
            "drop_fn",
            "first",
            "from_parse",
            "helper",
            "helper_fn",
            "in_const",
            "in_macro",
            "in_macro_method",
            "in_macro_path",
            "in_static",
            "is_valid",
            "len",
            "local",
            "macro_arg",
            "macro_bare",
            "map",
            "map_or",
            "on_field",
            "other",
            "second",
            "unwrap_or_else",
            "wake",
            "wake_unix",
            "wake_win",
        ]
    );
    assert!(extract(src, false).refs.mentions.is_empty());
}

/// Bug #414: a call's one-segment qualifier is a type use only when it
/// names a `type` alias declared in a block, module or file holding it.
#[test]
fn alias_qualifier_is_a_type_use() {
    let src = b"type Top = Vec<u8>;
fn f() {
    {
        type Op = Thing<u8>;
        Op::start();
        Op::<u8>::start();
        Op::start::<u8>();
    }
    Op::start();
    Top::new();
    Thing::new();
    io::stdin();
}
mod m {
    fn g() {
        Top::new();
    }
}
struct Item;
impl Iterator for X {
    type Item = u32;
    fn next(&mut self) -> Option<u32> {
        Item::new();
        None
    }
}
";
    let fp = extract(src, true);
    let uses: Vec<(String, u32)> = fp
        .refs
        .refs
        .iter()
        .filter(|r| r.kind == RefKind::TypeUse && r.qualifier.is_empty())
        .filter(|r| matches!(r.name.as_str(), "Op" | "Top" | "Thing" | "io" | "Item") && r.line > 4)
        .map(|r| (r.name.clone(), r.line))
        .collect();
    // Line 9 is outside the block that declares `Op`; `mod m` (line 16) is
    // another module, which does not see the file's `Top`; an associated
    // type (`Item`, line 24) is not named by a bare `Item::`.
    assert_eq!(
        uses,
        vec![
            ("Op".to_owned(), 5),
            ("Op".to_owned(), 6),
            ("Op".to_owned(), 7),
            ("Top".to_owned(), 10),
        ]
    );
}
