//! Python bindings.
//!
//! - Parameters: `def f(x: Foo, y: "mod.Bar" = None)` gives `x: Foo` and
//!   `y: mod.Bar`; a parameter with no annotation is untyped. The first
//!   parameter of a method (`self`, `cls`, any name) has the enclosing
//!   class, unless the method is a `@staticmethod`.
//! - Locals: `x: Foo` and `x: Foo = ...` are typed locals; `x = Foo(...)`
//!   and `x = mod.Foo(...)` are constructed (the last segment must start
//!   with an upper-case letter, so `x = make()` is not taken for a type).
//!   Both hold from the line after the statement (their line is its last
//!   line). At module level the same forms are recorded with no scope.
//! - Return types: `def f(...) -> Foo` gives a `Return` binding named `f`,
//!   scoped to the function; `-> Self` (and `"Self"`) is the enclosing
//!   class.
//! - Fields, scoped to the method or class that holds them (the resolver
//!   finds the class): in any method of the class that is not a
//!   static method (`__init__`, `setUp`, `setUpClass`, any other), with
//!   the method's first parameter for `self`: `self.a = Foo(...)`,
//!   `self.a: Foo` (`Self` is the class), and `self.a = a` where `a` is an
//!   annotated parameter of that method; in a class body, `a: Foo` and
//!   `a = Foo(...)`. Every other plain `self.a = ...` in a method
//!   (`self.a = None`, `self.a = make()`) is recorded untyped, so that two
//!   assignments that disagree make the field unknown; a lazy
//!   `self.a = None` then `self.a = Foo()` is unknown. Tuple targets,
//!   augmented assignments and `for`/`with` targets are not recorded.
//!   `__new__` counts as static.
//! - Annotations: `Optional[T]`, `T | None`, `Union[T, None]` and
//!   `"T"` (a string holding a dotted name) are `T`; any other subscript
//!   or generic is its head (`Foo[int]` is `Foo`, `list[Foo]` is `list`).
//!   A union of two types or more is not a written type.
//! - Untyped: every other name an assignment, `for`, comprehension,
//!   `with ... as`, `except ... as` or `:=` binds, so a rebinding hides an
//!   earlier type. Lambda parameters are recorded untyped in the enclosing
//!   function. `global`, `nonlocal`, `match` patterns and names bound by
//!   `import`, `def` or `class` inside a function are not recorded.

use std::sync::OnceLock;
use std::time::Instant;

use atlas_core::{BindingKind, TypeBinding};
use tree_sitter::Node;

use super::{RawBinding, TOP, visit};
use crate::lang::{text, text_one_line};

/// A written type: (dotted path before the last segment, last segment).
type Ty = (String, String);

/// Node kind ids of the grammar, looked up once.
struct Kinds {
    wanted: Vec<u16>,
    leaves: Vec<u16>,
}

fn kinds() -> &'static Kinds {
    static K: OnceLock<Kinds> = OnceLock::new();
    K.get_or_init(|| {
        let lang: tree_sitter::Language = tree_sitter_python::LANGUAGE.into();
        let ids = |names: &[&str]| -> Vec<u16> {
            names
                .iter()
                .map(|k| lang.id_for_node_kind(k, true))
                .filter(|&id| id != 0)
                .collect()
        };
        Kinds {
            wanted: ids(&[
                "function_definition",
                "lambda",
                "assignment",
                "for_statement",
                "for_in_clause",
                "as_pattern",
                "except_clause",
                "named_expression",
            ]),
            leaves: ids(&["string", "comment"]),
        }
    })
}

pub(super) fn walk(root: Node<'_>, src: &[u8], deadline: Instant) -> Option<Vec<RawBinding>> {
    let k = kinds();
    let mut out = Vec::new();
    let skip = |id: u16| k.leaves.contains(&id);
    visit(root, deadline, skip, |n, up| {
        if !k.wanted.contains(&n.kind_id()) {
            return;
        }
        match n.kind() {
            "function_definition" => function(n, up, src, &mut out),
            "lambda" => {
                if let Some(ps) = n.child_by_field_name("parameters") {
                    let mut c = ps.walk();
                    for p in ps.named_children(&mut c) {
                        if let Some(name) = param_name(p) {
                            push(&mut out, name, src, None, BindingKind::Local, None);
                        }
                    }
                }
            }
            "assignment" => assignment(n, up, src, &mut out),
            "for_statement" | "for_in_clause" => {
                if let Some(l) = n.child_by_field_name("left") {
                    untyped(l, src, &mut out);
                }
            }
            "as_pattern" => {
                if let Some(a) = n.child_by_field_name("alias") {
                    untyped(a, src, &mut out);
                }
            }
            "except_clause" => {
                if let Some(a) = n.child_by_field_name("alias") {
                    untyped(a, src, &mut out);
                }
            }
            "named_expression" => {
                if let Some(name) = n.child_by_field_name("name") {
                    push(&mut out, name, src, None, BindingKind::Local, None);
                }
            }
            _ => {}
        }
    })?;
    Some(out)
}

/// Record `name` with type `ty`. `line` overrides the name's own line (a
/// typed local holds from the line after its statement).
fn push(
    out: &mut Vec<RawBinding>,
    name: Node<'_>,
    src: &[u8],
    ty: Option<Ty>,
    kind: BindingKind,
    line: Option<u32>,
) {
    let (type_qualifier, type_name) = ty.unwrap_or_default();
    out.push(RawBinding {
        at: name.start_byte(),
        binding: TypeBinding {
            scope: None,
            name: text(name, src),
            type_name,
            type_qualifier,
            line: line.unwrap_or_else(|| row(name.start_position().row)),
            kind,
        },
    });
}

fn row(r: usize) -> u32 {
    u32::try_from(r + 1).unwrap_or(u32::MAX)
}

/// Every identifier a target pattern binds, with no type. Attributes and
/// subscripts (`a.b = `, `a[0] = `) bind nothing.
fn untyped(p: Node<'_>, src: &[u8], out: &mut Vec<RawBinding>) {
    match p.kind() {
        "identifier" => push(out, p, src, None, BindingKind::Local, None),
        "attribute" | "subscript" => {}
        _ => {
            let mut c = p.walk();
            for ch in p.named_children(&mut c) {
                untyped(ch, src, out);
            }
        }
    }
}

/// The name of a parameter node, for any parameter form.
fn param_name(p: Node<'_>) -> Option<Node<'_>> {
    match p.kind() {
        "identifier" => Some(p),
        "default_parameter" | "typed_default_parameter" => p
            .child_by_field_name("name")
            .filter(|n| n.kind() == "identifier"),
        "typed_parameter" | "list_splat_pattern" | "dictionary_splat_pattern" => {
            let mut c = p.walk();
            let first = p.named_children(&mut c).next()?;
            if first.kind() == "identifier" {
                Some(first)
            } else {
                param_name(first)
            }
        }
        _ => None,
    }
}

/// Whether parameter `p` is `*args` or `**kwargs` (its type is not the
/// value's).
fn is_splat(p: Node<'_>) -> bool {
    if matches!(p.kind(), "list_splat_pattern" | "dictionary_splat_pattern") {
        return true;
    }
    p.kind() == "typed_parameter" && {
        let mut c = p.walk();
        p.named_children(&mut c)
            .next()
            .is_some_and(|f| matches!(f.kind(), "list_splat_pattern" | "dictionary_splat_pattern"))
    }
}

/// The nearest enclosing definition of a node whose ancestors are `up`.
fn enclosing_def<'t>(up: &[Node<'t>]) -> Option<Node<'t>> {
    up.iter()
        .rev()
        .find(|p| matches!(p.kind(), "function_definition" | "class_definition"))
        .copied()
}

/// The class a method `f` (ancestors `up`) belongs to: the nearest
/// enclosing definition, when it is a class.
fn class_of<'t>(up: &[Node<'t>]) -> Option<Node<'t>> {
    enclosing_def(up).filter(|d| d.kind() == "class_definition")
}

/// The decorators of function `f`, as written (`staticmethod`,
/// `functools.cache`).
fn decorators(f: Node<'_>, up: &[Node<'_>], src: &[u8]) -> Vec<String> {
    let Some(d) = up.last().filter(|p| p.kind() == "decorated_definition") else {
        return Vec::new();
    };
    let _ = f;
    let mut c = d.walk();
    d.named_children(&mut c)
        .filter(|n| n.kind() == "decorator")
        .filter_map(|n| n.named_child(0))
        .map(|e| text_one_line(e, src))
        .collect()
}

fn function(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let class = class_of(up);
    let class_ty: Option<Ty> = class
        .and_then(|c| c.child_by_field_name("name"))
        .map(|n| (String::new(), text(n, src)));
    let is_static = is_static(f, up, src);
    if let Some(ps) = f.child_by_field_name("parameters") {
        let mut c = ps.walk();
        let mut first = true;
        for p in ps.named_children(&mut c) {
            let Some(name) = param_name(p) else {
                continue;
            };
            let ty = if first && class_ty.is_some() && !is_static && !is_splat(p) {
                class_ty.clone()
            } else if is_splat(p) {
                None
            } else {
                p.child_by_field_name("type")
                    .and_then(|t| annotation(t, src, class_ty.as_ref()))
            };
            first = false;
            push(out, name, src, ty, BindingKind::Param, None);
        }
    }
    if let (Some(name), Some(rt)) = (
        f.child_by_field_name("name"),
        f.child_by_field_name("return_type"),
    ) && let Some(ty) = annotation(rt, src, class_ty.as_ref())
    {
        push(out, name, src, Some(ty), BindingKind::Return, None);
    }
}

/// Where an assignment sits.
enum Place<'t> {
    Module,
    /// In an `if` or loop of a class body: not recorded.
    Skip,
    /// Directly in a class body.
    ClassBody,
    /// In a function (`def` node).
    Function(Node<'t>),
}

fn place<'t>(up: &[Node<'t>]) -> Place<'t> {
    match enclosing_def(up) {
        None => Place::Module,
        Some(d) if d.kind() == "function_definition" => Place::Function(d),
        Some(d) => {
            // Directly in the class body: block, expression_statement and
            // the assignment chain only.
            let at = up.iter().rposition(|p| *p == d).unwrap_or(0);
            if up[at + 1..]
                .iter()
                .all(|p| matches!(p.kind(), "block" | "expression_statement" | "assignment"))
            {
                Place::ClassBody
            } else {
                Place::Skip
            }
        }
    }
}

fn assignment(a: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let Some(left) = a.child_by_field_name("left") else {
        return;
    };
    // The statement's last line: `x = Foo(\n ...\n)` holds after it.
    let end = row(a.end_position().row);
    let ann = a.child_by_field_name("type");
    let value = a
        .child_by_field_name("right")
        // `a = b = Foo()`: the innermost value.
        .map(|mut r| {
            while r.kind() == "assignment" {
                match r.child_by_field_name("right") {
                    Some(n) => r = n,
                    None => break,
                }
            }
            r
        });
    let place = place(up);
    let class_ty = class_of(up)
        .and_then(|c| c.child_by_field_name("name"))
        .map(|n| (String::new(), text(n, src)));
    let written = || -> Option<(Ty, BindingKind)> {
        if let Some(t) = ann {
            return annotation(t, src, class_ty.as_ref()).map(|t| (t, BindingKind::Local));
        }
        value
            .and_then(|v| constructed(v, src))
            .map(|t| (t, BindingKind::Constructed))
    };
    if matches!(place, Place::Skip) {
        return;
    }
    match left.kind() {
        "identifier" => match place {
            Place::Skip => {}
            Place::ClassBody => {
                if let Some((ty, _)) = written() {
                    push(out, left, src, Some(ty), BindingKind::Field, None);
                }
            }
            Place::Module | Place::Function(_) => {
                match written() {
                    Some((ty, kind)) => push(out, left, src, Some(ty), kind, Some(end)),
                    None if ann.is_some() && value.is_none() => {
                        // `x: list[int]` with no value: no binding at all.
                        return;
                    }
                    None => push(out, left, src, None, BindingKind::Local, None),
                }
                if matches!(place, Place::Module) {
                    mark_top(out);
                }
            }
        },
        "attribute" => {
            // `self.a = ...` (or `cls.a = ...`) in a method of the class,
            // not a static one (issue #502: `setUp`, `setUpClass`, any
            // method, not only `__init__`).
            let Place::Function(f) = place else { return };
            let above = &up[..up.iter().rposition(|p| *p == f).unwrap_or(0)];
            let Some(class) = class_of(above) else { return };
            if is_static(f, above, src) || is_new(f, src) {
                return;
            }
            // `Self` in the method is this class.
            let class_ty = class
                .child_by_field_name("name")
                .map(|n| (String::new(), text(n, src)));
            let (Some(obj), Some(attr)) = (
                left.child_by_field_name("object"),
                left.child_by_field_name("attribute"),
            ) else {
                return;
            };
            if obj.kind() != "identifier" || Some(text(obj, src)) != first_param(f, src) {
                return;
            }
            let ty = match ann {
                Some(t) => annotation(t, src, class_ty.as_ref()),
                None => value.and_then(|v| constructed(v, src)),
            }
            .or_else(|| {
                value
                    .filter(|v| v.kind() == "identifier")
                    .and_then(|v| param_annotation(f, &text(v, src), src, class_ty.as_ref()))
            });
            // A field with no written type is still recorded, so that two
            // assignments that disagree make the field unknown.
            push(out, attr, src, ty, BindingKind::Field, None);
        }
        _ => {
            if !matches!(place, Place::ClassBody) {
                let from = out.len();
                untyped(left, src, out);
                if matches!(place, Place::Module) {
                    for b in &mut out[from..] {
                        b.binding.scope = TOP;
                    }
                }
            }
        }
    }
}

/// The binding just pushed is at module level.
fn mark_top(out: &mut [RawBinding]) {
    if let Some(b) = out.last_mut() {
        b.binding.scope = TOP;
    }
}

/// Whether function `f`, whose ancestors are `up`, is decorated
/// `@staticmethod` (or `abc.abstractstaticmethod`).
fn is_static(f: Node<'_>, up: &[Node<'_>], src: &[u8]) -> bool {
    decorators(f, up, src)
        .iter()
        .any(|d| d.ends_with("staticmethod"))
}

/// Whether function `f` is `__new__`: static without a decorator, its
/// first parameter is the class, so `cls.a = ...` there is no field of an
/// instance.
fn is_new(f: Node<'_>, src: &[u8]) -> bool {
    f.child_by_field_name("name")
        .is_some_and(|n| &src[n.byte_range()] == b"__new__")
}

/// The name of the first parameter of `f`.
fn first_param(f: Node<'_>, src: &[u8]) -> Option<String> {
    let ps = f.child_by_field_name("parameters")?;
    let mut c = ps.walk();
    let first = ps.named_children(&mut c).find_map(param_name)?;
    Some(text(first, src))
}

/// The written type of parameter `name` of function `f`.
fn param_annotation(f: Node<'_>, name: &str, src: &[u8], class_ty: Option<&Ty>) -> Option<Ty> {
    let ps = f.child_by_field_name("parameters")?;
    let mut c = ps.walk();
    let p = ps
        .named_children(&mut c)
        .find(|p| param_name(*p).is_some_and(|n| text(n, src) == name))?;
    if is_splat(p) {
        return None;
    }
    annotation(p.child_by_field_name("type")?, src, class_ty)
}

/// `Foo(...)` or `a.b.Foo(...)` with a capitalised last segment.
fn constructed(v: Node<'_>, src: &[u8]) -> Option<Ty> {
    if v.kind() != "call" {
        return None;
    }
    let ty = dotted(v.child_by_field_name("function")?, src)?;
    ty.1.starts_with(|c: char| c.is_ascii_uppercase())
        .then_some(ty)
}

/// A plain dotted name: `Foo`, `a.b.Foo`.
fn dotted(n: Node<'_>, src: &[u8]) -> Option<Ty> {
    match n.kind() {
        "identifier" => Some((String::new(), text(n, src))),
        "attribute" => {
            let obj = n.child_by_field_name("object")?;
            let (q, last) = dotted(obj, src)?;
            let path = if q.is_empty() {
                last
            } else {
                format!("{q}.{last}")
            };
            Some((path, text(n.child_by_field_name("attribute")?, src)))
        }
        _ => None,
    }
}

/// A dotted name held in a string (`"Foo"`, `"a.Foo"`).
fn from_str(s: &str) -> Option<Ty> {
    let s = s.trim();
    if s.is_empty()
        || !s.split('.').all(|seg| {
            let mut ch = seg.chars();
            ch.next().is_some_and(|c| c == '_' || c.is_alphabetic())
                && ch.all(|c| c == '_' || c.is_alphanumeric())
        })
    {
        return None;
    }
    Some(match s.rsplit_once('.') {
        Some((q, l)) => (q.to_owned(), l.to_owned()),
        None => (String::new(), s.to_owned()),
    })
}

fn is_none(n: Node<'_>, src: &[u8]) -> bool {
    n.kind() == "none"
        || (n.kind() == "type" && n.named_child(0).is_some_and(|c| is_none(c, src)))
        || &src[n.byte_range()] == b"None"
}

/// The type an annotation names (see the module text). `class_ty` is the
/// enclosing class, for `Self`.
fn annotation(t: Node<'_>, src: &[u8], class_ty: Option<&Ty>) -> Option<Ty> {
    let ty = annotation_inner(t, src, 0)?;
    if ty.1 == "Self" && (ty.0.is_empty() || ty.0 == "typing" || ty.0 == "typing_extensions") {
        return class_ty.cloned();
    }
    Some(ty)
}

/// The arguments of a subscript or generic annotation.
fn type_args(n: Node<'_>) -> Vec<Node<'_>> {
    let mut c = n.walk();
    match n.kind() {
        "generic_type" => n
            .named_children(&mut c)
            .filter(|ch| ch.kind() == "type_parameter")
            .flat_map(|tp| {
                let mut c2 = tp.walk();
                tp.named_children(&mut c2).collect::<Vec<_>>()
            })
            .collect(),
        "subscript" => {
            let mut v: Vec<Node<'_>> = n.children_by_field_name("subscript", &mut c).collect();
            if v.len() == 1 && v[0].kind() == "tuple" {
                let t = v[0];
                let mut c2 = t.walk();
                v = t.named_children(&mut c2).collect();
            }
            v
        }
        _ => Vec::new(),
    }
}

/// The head of a subscript or generic annotation, as a dotted name.
fn type_head(n: Node<'_>, src: &[u8]) -> Option<Ty> {
    match n.kind() {
        "generic_type" => dotted(n.named_child(0)?, src),
        "subscript" => dotted(n.child_by_field_name("value")?, src),
        _ => None,
    }
}

/// The one member of a union that is not `None`.
fn one_of(members: &[Node<'_>], src: &[u8], depth: usize) -> Option<Ty> {
    let rest: Vec<Node<'_>> = members
        .iter()
        .copied()
        .filter(|m| !is_none(*m, src))
        .collect();
    match rest.as_slice() {
        [one] => annotation_inner(*one, src, depth + 1),
        _ => None,
    }
}

/// The members of a `|` chain (`A | B | None`).
fn union_members<'t>(n: Node<'t>, out: &mut Vec<Node<'t>>) {
    match n.kind() {
        "binary_operator" | "union_type" => {
            let mut c = n.walk();
            for ch in n.named_children(&mut c) {
                union_members(ch, out);
            }
        }
        "type"
            if n.named_child(0)
                .is_some_and(|c| matches!(c.kind(), "binary_operator" | "union_type")) =>
        {
            union_members(n.named_child(0).expect("checked"), out);
        }
        _ => out.push(n),
    }
}

fn annotation_inner(t: Node<'_>, src: &[u8], depth: usize) -> Option<Ty> {
    if depth > 8 {
        return None;
    }
    match t.kind() {
        "type" => annotation_inner(t.named_child(0)?, src, depth + 1),
        "identifier" | "attribute" => dotted(t, src),
        "string" => {
            let mut c = t.walk();
            let content: Vec<Node<'_>> = t
                .named_children(&mut c)
                .filter(|n| n.kind() == "string_content")
                .collect();
            match content.as_slice() {
                [one] => from_str(std::str::from_utf8(&src[one.byte_range()]).ok()?),
                _ => None,
            }
        }
        "binary_operator" | "union_type" => {
            let mut m = Vec::new();
            union_members(t, &mut m);
            one_of(&m, src, depth)
        }
        "generic_type" | "subscript" => {
            let head = type_head(t, src)?;
            let args = type_args(t);
            match head.1.as_str() {
                "Optional" if args.len() == 1 => annotation_inner(args[0], src, depth + 1),
                "Union" => one_of(&args, src, depth),
                "Annotated" => annotation_inner(*args.first()?, src, depth + 1),
                _ => Some(head),
            }
        }
        _ => None,
    }
}
