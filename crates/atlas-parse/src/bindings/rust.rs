//! Rust bindings.
//!
//! - Parameters: `fn f(x: Foo, y: &mut Bar)` gives `x: Foo` and `y: Bar`;
//!   `self` (any form) has the `impl` type, or the trait inside a trait. A
//!   parameter whose type is a generic parameter with one trait bound
//!   (inline or in a `where` clause, on the function or its `impl`) has the
//!   bound; `impl Trait` and `dyn Trait` are `Trait`. Closure parameters
//!   are parameters of the enclosing function.
//! - Locals: `let x: Foo` is a typed local, holding from the line after
//!   the statement (its line is the statement's last line); `let x = Foo::new(..)`,
//!   `let x = a::Foo::new(..)` and `let x = Foo { .. }` are constructed
//!   (`Self` is the `impl` type; the type's name must start with an
//!   upper-case letter, so `module::new()` is not taken for a type).
//! - Return types: `fn f(..) -> Foo` (also a trait's `fn f(..) -> Self;`)
//!   gives a `Return` binding named `f`, scoped to the function, with
//!   `Foo`; references and `Box`, `Arc` and `Rc` are removed (method calls
//!   reach through them), `Option` is not. `-> Result<T, E>` (any path
//!   ending in `Result`) and `-> Option<T>` give a `ReturnTry` binding with
//!   `T` instead: the value's type after `?`.
//! - Fields: named fields of a `struct` or `union` (`cache: Cache`), and
//!   tuple struct fields by position (`0`, `1`).
//! - Wrappers removed, a fixed list: references, `Box<T>`, `Arc<T>`,
//!   `Rc<T>` and `Option<T>`, to `T`. Generic arguments of other types are
//!   dropped (`Foo<T>` is `Foo`). Any other type form (tuples, slices,
//!   arrays, function types, `impl A + B`) is not a written type.
//! - A typed local in a nested block, or a typed closure parameter, is
//!   followed by an untyped binding of the name at the end of the block
//!   or closure, so it does not reach the code after it.
//! - Untyped: every other name a pattern binds (`let (a, b)`, `for x in`,
//!   `if let Some(x)`, `match` arms, closure parameters with no type) is
//!   recorded with an empty type, so a rebinding hides an earlier type.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Instant;

use atlas_core::{BindingKind, TypeBinding};
use tree_sitter::Node;

use super::{RawBinding, visit};
use crate::lang::text_one_line;

/// Types whose single generic argument stands for the value's type.
const WRAPPERS: &[&str] = &["Box", "Arc", "Rc", "Option"];

/// The wrappers a method call reaches through (`Deref`), for return types.
const DEREF_WRAPPERS: &[&str] = &["Box", "Arc", "Rc"];

/// Bounds that say nothing about a value's methods in the workspace; left
/// out when choosing a generic parameter's one bound.
const MARKER_BOUNDS: &[&str] = &[
    "Send",
    "Sync",
    "Sized",
    "Unpin",
    "Copy",
    "Clone",
    "Debug",
    "Display",
    "Default",
    "Eq",
    "PartialEq",
    "Ord",
    "PartialOrd",
    "Hash",
];

/// A written type: (path before the last segment, last segment).
type Ty = (String, String);

/// Node kind ids of the grammar, looked up once.
struct Kinds {
    /// The kinds the walk acts on.
    wanted: Vec<u16>,
    /// Kinds whose children hold no binding: macro token trees, comments,
    /// strings.
    leaves: Vec<u16>,
}

fn kinds() -> &'static Kinds {
    static K: OnceLock<Kinds> = OnceLock::new();
    K.get_or_init(|| {
        let lang: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
        let ids = |names: &[&str]| -> Vec<u16> {
            names
                .iter()
                .map(|k| lang.id_for_node_kind(k, true))
                .filter(|&id| id != 0)
                .collect()
        };
        Kinds {
            wanted: ids(&[
                "function_item",
                "function_signature_item",
                "closure_expression",
                "let_declaration",
                "for_expression",
                "let_condition",
                "match_pattern",
                "field_declaration",
                "ordered_field_declaration_list",
            ]),
            leaves: ids(&[
                "token_tree",
                "line_comment",
                "block_comment",
                "string_literal",
                "raw_string_literal",
            ]),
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
            "function_item" => {
                function(n, up, src, &mut out);
                return_type(n, up, src, &mut out);
            }
            "function_signature_item" => return_type(n, up, src, &mut out),
            "closure_expression" => closure(n, up, src, &mut out),
            "let_declaration" => let_decl(n, up, src, &mut out),
            "for_expression" | "let_condition" => {
                if let Some(p) = n.child_by_field_name("pattern") {
                    untyped(p, src, BindingKind::Local, &mut out);
                }
            }
            "match_pattern" => {
                let mut c = n.walk();
                for (i, ch) in n.named_children(&mut c).enumerate() {
                    if n.field_name_for_named_child(i as u32) != Some("condition") {
                        untyped(ch, src, BindingKind::Local, &mut out);
                    }
                }
            }
            "field_declaration" => field(n, up, src, &mut out),
            "ordered_field_declaration_list" => tuple_fields(n, up, src, &mut out),
            _ => {}
        }
    })?;
    Some(out)
}

fn push(out: &mut Vec<RawBinding>, name: Node<'_>, src: &[u8], ty: Option<Ty>, kind: BindingKind) {
    let (type_qualifier, type_name) = ty.unwrap_or_default();
    out.push(RawBinding {
        at: name.start_byte(),
        binding: TypeBinding {
            scope: None,
            name: crate::lang::text(name, src),
            type_name,
            type_qualifier,
            line: u32::try_from(name.start_position().row + 1).unwrap_or(u32::MAX),
            kind,
        },
    });
}

/// Every name pattern `p` binds, with no type.
fn untyped(p: Node<'_>, src: &[u8], kind: BindingKind, out: &mut Vec<RawBinding>) {
    let mut names = Vec::new();
    pattern_names(p, &mut names);
    for n in names {
        push(out, n, src, None, kind);
    }
}

/// The identifiers a pattern binds: not the path of a tuple struct or
/// struct pattern, not a field name that is followed by its own pattern.
fn pattern_names<'t>(p: Node<'t>, out: &mut Vec<Node<'t>>) {
    match p.kind() {
        "identifier" | "shorthand_field_identifier" => out.push(p),
        "scoped_identifier"
        | "generic_type"
        | "scoped_type_identifier"
        | "type_identifier"
        | "field_identifier" => {}
        k if k.ends_with("_literal") || k == "macro_invocation" => {}
        _ => {
            let skip_type = matches!(p.kind(), "tuple_struct_pattern" | "struct_pattern");
            let mut c = p.walk();
            for (i, ch) in p.named_children(&mut c).enumerate() {
                let field = p.field_name_for_named_child(i as u32);
                if skip_type && field == Some("type") {
                    continue;
                }
                if field == Some("condition") {
                    continue;
                }
                pattern_names(ch, out);
            }
        }
    }
}

/// The single identifier a pattern binds (`x`, `mut x`, `ref x`), if it is
/// that simple.
fn simple_name(p: Node<'_>) -> Option<Node<'_>> {
    match p.kind() {
        "identifier" => Some(p),
        "mut_pattern" | "ref_pattern" => {
            let mut c = p.walk();
            let inner: Vec<Node<'_>> = p.named_children(&mut c).collect();
            inner
                .iter()
                .rev()
                .find(|n| n.kind() != "mutable_specifier")
                .and_then(|&n| simple_name(n))
        }
        _ => None,
    }
}

/// What a type means at a binding: the `impl` type for `Self`, and generic
/// parameters with their one bound.
struct TypeCtx {
    self_ty: Option<Ty>,
    /// Generic parameter name to its one usable bound (`None`: no single
    /// bound, so not a written type).
    generics: HashMap<String, Option<Ty>>,
}

impl TypeCtx {
    /// The context of code inside `n`, whose ancestors are `up` (root
    /// first): the nearest enclosing `impl` or trait, and the generic
    /// parameters of `n` (a function) or the nearest enclosing function,
    /// and of that `impl` (or of the struct, for its fields).
    fn at(n: Node<'_>, up: &[Node<'_>], src: &[u8]) -> TypeCtx {
        let mut ctx = TypeCtx {
            self_ty: None,
            generics: HashMap::new(),
        };
        let mut owners = Vec::new();
        if n.kind() == "function_item" {
            owners.push(n);
        }
        for &p in up.iter().rev() {
            match p.kind() {
                "impl_item" => {
                    owners.push(p);
                    ctx.self_ty = p.child_by_field_name("type").and_then(|t| {
                        let bare = TypeCtx {
                            self_ty: None,
                            generics: HashMap::new(),
                        };
                        bare.base(t, src)
                    });
                    break;
                }
                "trait_item" => {
                    ctx.self_ty = p
                        .child_by_field_name("name")
                        .map(|t| (String::new(), crate::lang::text(t, src)));
                    break;
                }
                // A function nested in another: the outer one's generics
                // are not visible.
                "function_item" if owners.is_empty() => owners.push(p),
                "function_item" => {}
                // A field's type may name the struct's generic parameters.
                "struct_item" | "union_item" => {
                    owners.push(p);
                    break;
                }
                _ => {}
            }
        }
        // Bounds of every owner, outermost first, so the function's own
        // parameters shadow the `impl`'s.
        let mut bounds: HashMap<String, Vec<Node<'_>>> = HashMap::new();
        let mut declared: Vec<String> = Vec::new();
        for o in owners.iter().rev() {
            if let Some(tp) = o.child_by_field_name("type_parameters") {
                let mut c = tp.walk();
                for p in tp.named_children(&mut c) {
                    if p.kind() != "type_parameter" {
                        continue;
                    }
                    let Some(name) = p.child_by_field_name("name") else {
                        continue;
                    };
                    let name = crate::lang::text(name, src);
                    let v = bounds.entry(name.clone()).or_default();
                    v.clear();
                    declared.push(name);
                    if let Some(b) = p.child_by_field_name("bounds") {
                        let mut c2 = b.walk();
                        v.extend(b.named_children(&mut c2));
                    }
                }
            }
            let mut c = o.walk();
            for w in o.children(&mut c).filter(|c| c.kind() == "where_clause") {
                let mut c2 = w.walk();
                for pred in w.named_children(&mut c2) {
                    let (Some(left), Some(b)) = (
                        pred.child_by_field_name("left"),
                        pred.child_by_field_name("bounds"),
                    ) else {
                        continue;
                    };
                    if left.kind() != "type_identifier" {
                        continue;
                    }
                    let mut c3 = b.walk();
                    bounds
                        .entry(crate::lang::text(left, src))
                        .or_default()
                        .extend(b.named_children(&mut c3));
                }
            }
        }
        let bare = TypeCtx {
            self_ty: None,
            generics: HashMap::new(),
        };
        for name in declared {
            let usable: Vec<Ty> = bounds
                .get(&name)
                .into_iter()
                .flatten()
                .filter(|b| !matches!(b.kind(), "lifetime" | "removed_trait_bound"))
                .filter_map(|&b| bare.base(b, src).or(Some((String::new(), String::new()))))
                .filter(|(_, n)| !MARKER_BOUNDS.contains(&n.as_str()))
                .collect();
            let one = match usable.as_slice() {
                [t] if !t.1.is_empty() => Some(t.clone()),
                _ => None,
            };
            ctx.generics.insert(name, one);
        }
        ctx
    }

    /// The written type of type node `t`, wrappers removed.
    fn ty(&self, t: Node<'_>, src: &[u8]) -> Option<Ty> {
        self.ty_with(t, src, WRAPPERS)
    }

    /// [`TypeCtx::ty`] with the given wrappers removed.
    fn ty_with(&self, t: Node<'_>, src: &[u8], wrappers: &[&str]) -> Option<Ty> {
        match t.kind() {
            "reference_type" => self.ty_with(t.child_by_field_name("type")?, src, wrappers),
            "dynamic_type" | "abstract_type" => self.base(t.child_by_field_name("trait")?, src),
            "generic_type" => {
                let base = self.base(t, src)?;
                let std_path = base.0.is_empty()
                    || ["std", "alloc", "core", "::std", "::alloc", "::core"]
                        .iter()
                        .any(|p| base.0 == *p || base.0.starts_with(&format!("{p}::")));
                if std_path && wrappers.contains(&base.1.as_str()) {
                    let args = t.child_by_field_name("type_arguments")?;
                    let mut c = args.walk();
                    let types: Vec<Node<'_>> = args
                        .named_children(&mut c)
                        .filter(|n| n.kind() != "lifetime")
                        .collect();
                    return match types.as_slice() {
                        [one] => self.ty_with(*one, src, wrappers),
                        _ => None,
                    };
                }
                Some(base)
            }
            "type_identifier" | "scoped_type_identifier" => self.base(t, src),
            _ => None,
        }
    }

    /// A type name without generic arguments: `Self` is the `impl` type, a
    /// generic parameter its one bound.
    fn base(&self, t: Node<'_>, src: &[u8]) -> Option<Ty> {
        match t.kind() {
            "type_identifier" | "identifier" => {
                let name = crate::lang::text(t, src);
                if name == "Self" {
                    return self.self_ty.clone();
                }
                if let Some(g) = self.generics.get(&name) {
                    return g.clone();
                }
                Some((String::new(), name))
            }
            "scoped_type_identifier" | "scoped_identifier" => {
                let name = crate::lang::text(t.child_by_field_name("name")?, src);
                let path = t
                    .child_by_field_name("path")
                    .map(|p| text_one_line(p, src))
                    .unwrap_or_default();
                if path.contains('<') {
                    return None;
                }
                Some((path, name))
            }
            "generic_type" => self.base(t.child_by_field_name("type")?, src),
            _ => None,
        }
    }
}

fn function(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let Some(params) = f.child_by_field_name("parameters") else {
        return;
    };
    let ctx = TypeCtx::at(f, up, src);
    let mut c = params.walk();
    for p in params.named_children(&mut c) {
        match p.kind() {
            "self_parameter" => {
                let mut c2 = p.walk();
                if let Some(s) = p.named_children(&mut c2).find(|n| n.kind() == "self") {
                    push(out, s, src, ctx.self_ty.clone(), BindingKind::Param);
                }
            }
            "parameter" => param(p, src, &ctx, out),
            _ => {}
        }
    }
}

/// The `Return` or `ReturnTry` binding of function `f` (see the module
/// text), at its return type.
fn return_type(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let (Some(name), Some(t)) = (
        f.child_by_field_name("name"),
        f.child_by_field_name("return_type"),
    ) else {
        return;
    };
    let ctx = TypeCtx::at(f, up, src);
    // `Result<T, ..>` or `Option<T>`: `T` after `?`.
    let unwrapped = (t.kind() == "generic_type")
        .then(|| ctx.base(t, src))
        .flatten()
        .filter(|(_, n)| n == "Result" || n == "Option")
        .and_then(|_| {
            let args = t.child_by_field_name("type_arguments")?;
            let mut c = args.walk();
            let first = args
                .named_children(&mut c)
                .find(|n| n.kind() != "lifetime")?;
            Some(ctx.ty_with(first, src, DEREF_WRAPPERS))
        });
    let (ty, kind) = match unwrapped {
        Some(ty) => (ty, BindingKind::ReturnTry),
        None => (ctx.ty_with(t, src, DEREF_WRAPPERS), BindingKind::Return),
    };
    let Some(ty) = ty else {
        return;
    };
    out.push(RawBinding {
        at: t.start_byte(),
        binding: TypeBinding {
            scope: None,
            name: crate::lang::text(name, src),
            type_name: ty.1,
            type_qualifier: ty.0,
            line: u32::try_from(t.start_position().row + 1).unwrap_or(u32::MAX),
            kind,
        },
    });
}

fn param(p: Node<'_>, src: &[u8], ctx: &TypeCtx, out: &mut Vec<RawBinding>) {
    let Some(pat) = p.child_by_field_name("pattern") else {
        return;
    };
    if pat.kind() == "self" {
        // `self: Box<Self>` and the like.
        push(out, pat, src, ctx.self_ty.clone(), BindingKind::Param);
        return;
    }
    match simple_name(pat) {
        Some(n) => {
            let ty = p.child_by_field_name("type").and_then(|t| ctx.ty(t, src));
            push(out, n, src, ty, BindingKind::Param);
        }
        None => untyped(pat, src, BindingKind::Param, out),
    }
}

fn closure(cl: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let Some(params) = cl.child_by_field_name("parameters") else {
        return;
    };
    let ctx = TypeCtx::at(cl, up, src);
    let mut c = params.walk();
    for p in params.named_children(&mut c) {
        if p.kind() == "parameter" {
            let before = out.len();
            param(p, src, &ctx, out);
            // The closure's parameter does not reach the code after it.
            let typed: Vec<Node<'_>> = p
                .child_by_field_name("pattern")
                .and_then(simple_name)
                .filter(|_| {
                    out[before..]
                        .iter()
                        .any(|b| !b.binding.type_name.is_empty())
                })
                .into_iter()
                .collect();
            for n in typed {
                end_marker(cl, n, src, out);
            }
        } else {
            untyped(p, src, BindingKind::Param, out);
        }
    }
}

fn let_decl(l: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let Some(pat) = l.child_by_field_name("pattern") else {
        return;
    };
    let Some(name) = simple_name(pat) else {
        untyped(pat, src, BindingKind::Local, out);
        return;
    };
    let ctx = TypeCtx::at(l, up, src);
    let typed = match l.child_by_field_name("type").and_then(|t| ctx.ty(t, src)) {
        Some(ty) => Some((ty, BindingKind::Local)),
        None => l
            .child_by_field_name("value")
            .and_then(|v| constructed(v, src, &ctx))
            .map(|ty| (ty, BindingKind::Constructed)),
    };
    let Some((ty, kind)) = typed else {
        push(out, name, src, None, BindingKind::Local);
        return;
    };
    push(out, name, src, Some(ty), kind);
    // Holds from the line after the statement: not in its own value.
    if let Some(b) = out.last_mut() {
        b.binding.line = line_of_end(l);
    }
    // In a nested block: the name is unknown again after it.
    if let Some(&block) = up.last()
        && !(up.len() >= 2 && up[up.len() - 2].kind() == "function_item")
    {
        end_marker(block, name, src, out);
    }
}

/// The 1-based line `n` ends on.
fn line_of_end(n: Node<'_>) -> u32 {
    u32::try_from(n.end_position().row + 1).unwrap_or(u32::MAX)
}

/// An untyped binding of `name` at the end of `block`, so a typed binding
/// inside it does not reach the code after it.
fn end_marker(block: Node<'_>, name: Node<'_>, src: &[u8], out: &mut Vec<RawBinding>) {
    out.push(RawBinding {
        at: block.end_byte().saturating_sub(1),
        binding: TypeBinding {
            scope: None,
            name: crate::lang::text(name, src),
            type_name: String::new(),
            type_qualifier: String::new(),
            line: line_of_end(block),
            kind: BindingKind::Local,
        },
    });
}

/// The type a constructor expression builds: `Foo::new(..)`,
/// `a::Foo::new(..)`, `Foo { .. }`, with `Self` for the `impl` type.
fn constructed(v: Node<'_>, src: &[u8], ctx: &TypeCtx) -> Option<Ty> {
    let ty = match v.kind() {
        "call_expression" => {
            let mut f = v.child_by_field_name("function")?;
            if f.kind() == "generic_function" {
                f = f.child_by_field_name("function")?;
            }
            if f.kind() != "scoped_identifier"
                || f.child_by_field_name("name")
                    .is_none_or(|n| crate::lang::text(n, src) != "new")
            {
                return None;
            }
            ctx.base(f.child_by_field_name("path")?, src)?
        }
        "struct_expression" => {
            let n = v.child_by_field_name("name")?;
            match n.kind() {
                "generic_type_with_turbofish" => ctx.base(n.child_by_field_name("type")?, src)?,
                _ => ctx.base(n, src)?,
            }
        }
        _ => return None,
    };
    ty.1.starts_with(|c: char| c.is_ascii_uppercase())
        .then_some(ty)
}

/// Whether the node whose ancestors are `up` is directly inside a
/// `struct` or `union` item (`back` levels up), not an enum variant.
fn in_struct(up: &[Node<'_>], back: usize) -> bool {
    up.len() >= back && matches!(up[up.len() - back].kind(), "struct_item" | "union_item")
}

fn field(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    // field_declaration < field_declaration_list < struct_item.
    if !in_struct(up, 2) {
        return;
    }
    let Some(name) = f.child_by_field_name("name") else {
        return;
    };
    let ctx = TypeCtx::at(f, up, src);
    let ty = f.child_by_field_name("type").and_then(|t| ctx.ty(t, src));
    push(out, name, src, ty, BindingKind::Field);
}

fn tuple_fields(list: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    if !in_struct(up, 1) {
        return;
    }
    let ctx = TypeCtx::at(list, up, src);
    let mut c = list.walk();
    let types: Vec<Node<'_>> = list.children_by_field_name("type", &mut c).collect();
    for (i, t) in types.into_iter().enumerate() {
        let (type_qualifier, type_name) = ctx.ty(t, src).unwrap_or_default();
        out.push(RawBinding {
            at: t.start_byte(),
            binding: TypeBinding {
                scope: None,
                name: i.to_string(),
                type_name,
                type_qualifier,
                line: u32::try_from(t.start_position().row + 1).unwrap_or(u32::MAX),
                kind: BindingKind::Field,
            },
        });
    }
}
