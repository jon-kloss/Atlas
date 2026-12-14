//! TypeScript, TSX and JavaScript bindings (story #406).
//!
//! - `this`: inside a named class, `this` has the class (one `Param`
//!   binding at the class body). A `function` expression or an
//!   object-literal method inside a class binds its own `this`: untyped
//!   there, and the class again from the line after it ends. A nested
//!   `function` declaration (a symbol) gets an untyped `this` of its own.
//! - Parameters: `x: Foo` and `x?: Foo` are typed; every other parameter
//!   form (patterns, rest, `this:` parameters, JavaScript parameters) is
//!   untyped. A constructor parameter property (`private x: Foo`) is also a
//!   field of the class. A typed parameter is followed by an untyped
//!   binding of its name from the line after its function ends, so a
//!   callback's parameter does not reach the code after the callback.
//! - Locals: `const x: Foo = ..` is a typed local, `const x = new Foo(..)`
//!   (also `new a.Foo<T>(..)`; the name must start with an upper-case
//!   letter) is constructed; both hold from the line after the statement.
//!   A typed or constructed `let` or `const` inside a nested block (not a
//!   function body, not the top level) is followed by an untyped binding
//!   from the line after the block. Other declarators, destructuring,
//!   `for (const x of ..)` and `catch (e)` bind untyped names. A top-level
//!   declaration is a symbol itself: its bindings are marked module-level
//!   (`TOP`, no scope), as Python's are.
//! - Fields: a class property with a type (`scene: Scene`, `#x?: Foo`) or
//!   a `new Foo()` value, an interface property signature with a type, and
//!   a property signature of an object type that is the whole value of a
//!   type alias (`type A = { scene: Scene }`, story #419; scoped to the
//!   alias); any other class property is an untyped field.
//! - Return types: a function, method or signature with a return
//!   annotation, and an arrow function or function expression that is the
//!   value of a declarator (named after it), give a `Return` binding.
//!   `Promise<T>` is not unwrapped.
//! - Written types: a type name, `a.B`, `Foo<T>` (as `Foo`), an indexed
//!   access type `A["x"]` or `a.A["x"]["y"]` whose keys are string
//!   literals that are plain names (story #419: qualifier `A` or `a.A`,
//!   name `[x]` or `[x][y]`), and a union of one of those with `null` or
//!   `undefined`. Arrays, other unions, function, object and literal types
//!   are not written types (the binding is untyped).
//! - Body marks: a `Param` binding with an empty name at the start of
//!   every function body. A function's own parameters are the bindings of
//!   its scope before its mark; a callback's parameters, which belong to
//!   the function around the callback, come after it.
//! - JavaScript has no annotations: only `this`, `new Foo()` locals and
//!   fields, and untyped names.

use std::sync::OnceLock;
use std::time::Instant;

use atlas_core::{BindingKind, Lang, TypeBinding};
use tree_sitter::Node;

use super::{RawBinding, TOP, visit};
use crate::lang::{text, text_one_line};

/// A written type: (path before the last segment, last segment).
type Ty = (String, String);

/// Node kind ids of one grammar, looked up once.
struct Kinds {
    wanted: Vec<u16>,
    leaves: Vec<u16>,
}

const WANTED: &[&str] = &[
    "class_declaration",
    "abstract_class_declaration",
    "class",
    "public_field_definition",
    "field_definition",
    "property_signature",
    "method_definition",
    "method_signature",
    "abstract_method_signature",
    "function_signature",
    "function_declaration",
    "generator_function_declaration",
    "function_expression",
    "function",
    "generator_function",
    "arrow_function",
    "variable_declarator",
    "for_in_statement",
    "catch_clause",
];

const LEAVES: &[&str] = &["comment", "string", "template_string", "regex"];

fn kinds(lang: Lang) -> &'static Kinds {
    static TS: OnceLock<Kinds> = OnceLock::new();
    static TSX: OnceLock<Kinds> = OnceLock::new();
    static JS: OnceLock<Kinds> = OnceLock::new();
    let (cell, language): (&OnceLock<Kinds>, fn() -> tree_sitter::Language) = match lang {
        Lang::TypeScript => (&TS, || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        Lang::Tsx => (&TSX, || tree_sitter_typescript::LANGUAGE_TSX.into()),
        _ => (&JS, || tree_sitter_javascript::LANGUAGE.into()),
    };
    cell.get_or_init(|| {
        let l = language();
        let ids = |names: &[&str]| -> Vec<u16> {
            names
                .iter()
                .flat_map(|k| [l.id_for_node_kind(k, true), l.id_for_node_kind(k, false)])
                .filter(|&id| id != 0)
                .collect()
        };
        Kinds {
            wanted: ids(WANTED),
            leaves: ids(LEAVES),
        }
    })
}

fn is_class(k: &str) -> bool {
    matches!(
        k,
        "class_declaration" | "abstract_class_declaration" | "class"
    )
}

/// Function-like nodes with a body.
fn is_function(k: &str) -> bool {
    matches!(
        k,
        "method_definition"
            | "function_declaration"
            | "generator_function_declaration"
            | "function_expression"
            | "function"
            | "generator_function"
            | "arrow_function"
    )
}

pub(super) fn walk(
    lang: Lang,
    root: Node<'_>,
    src: &[u8],
    deadline: Instant,
) -> Option<Vec<RawBinding>> {
    let k = kinds(lang);
    let mut out = Vec::new();
    let skip = |id: u16| k.leaves.contains(&id);
    visit(root, deadline, skip, |n, up| {
        if !k.wanted.contains(&n.kind_id()) {
            return;
        }
        match n.kind() {
            c if is_class(c) => class(n, src, &mut out),
            "public_field_definition" | "field_definition" => field(n, up, src, &mut out),
            "property_signature" => {
                if up.last().is_some_and(|p| p.kind() == "interface_body") || alias_member(up) {
                    field(n, up, src, &mut out);
                }
            }
            "method_signature" | "abstract_method_signature" | "function_signature" => {
                return_type(n, None, src, &mut out);
            }
            f if is_function(f) => function(n, up, src, &mut out),
            "variable_declarator" => {
                let start = out.len();
                declarator(n, up, src, &mut out);
                if top_level(up) {
                    for b in &mut out[start..] {
                        b.binding.scope = TOP;
                    }
                }
            }
            "for_in_statement" => {
                if let Some(l) = n.child_by_field_name("left") {
                    untyped(l, src, BindingKind::Local, &mut out);
                }
            }
            "catch_clause" => {
                if let Some(p) = n.child_by_field_name("parameter") {
                    untyped(p, src, BindingKind::Local, &mut out);
                }
            }
            _ => {}
        }
    })?;
    Some(out)
}

fn line(row: usize) -> u32 {
    u32::try_from(row + 1).unwrap_or(u32::MAX)
}

/// The line after the one `n` ends on.
fn line_after(n: Node<'_>) -> u32 {
    line(n.end_position().row + 1)
}

fn push(
    out: &mut Vec<RawBinding>,
    at: usize,
    name: String,
    ln: u32,
    ty: Option<Ty>,
    kind: BindingKind,
) {
    let (type_qualifier, type_name) = ty.unwrap_or_default();
    out.push(RawBinding {
        at,
        binding: TypeBinding {
            scope: None,
            name,
            type_name,
            type_qualifier,
            line: ln,
            kind,
        },
    });
}

/// A binding at name node `name`.
fn push_at(
    out: &mut Vec<RawBinding>,
    name: Node<'_>,
    src: &[u8],
    ty: Option<Ty>,
    kind: BindingKind,
) {
    push(
        out,
        name.start_byte(),
        text(name, src),
        line(name.start_position().row),
        ty,
        kind,
    );
}

/// Every name pattern `p` binds, with no type.
fn untyped(p: Node<'_>, src: &[u8], kind: BindingKind, out: &mut Vec<RawBinding>) {
    let mut names = Vec::new();
    pattern_names(p, &mut names);
    for n in names {
        push_at(out, n, src, None, kind);
    }
}

/// The identifiers a pattern binds: not property keys, not default values.
fn pattern_names<'t>(p: Node<'t>, out: &mut Vec<Node<'t>>) {
    match p.kind() {
        "identifier" | "shorthand_property_identifier_pattern" => out.push(p),
        "assignment_pattern" | "object_assignment_pattern" => {
            if let Some(l) = p.child_by_field_name("left") {
                pattern_names(l, out);
            }
        }
        "pair_pattern" => {
            if let Some(v) = p.child_by_field_name("value") {
                pattern_names(v, out);
            }
        }
        "object_pattern" | "array_pattern" | "rest_pattern" => {
            let mut c = p.walk();
            for ch in p.named_children(&mut c) {
                pattern_names(ch, out);
            }
        }
        // `const` in `for (const x of ..)` and the like are not names.
        _ => {}
    }
}

/// The written type of type node `t` (see the module text).
fn ty(t: Node<'_>, src: &[u8]) -> Option<Ty> {
    match t.kind() {
        "type_annotation" | "parenthesized_type" => ty(t.named_child(0)?, src),
        "type_identifier" => Some((String::new(), text(t, src))),
        "nested_type_identifier" => {
            let module = t.child_by_field_name("module")?;
            let name = t.child_by_field_name("name")?;
            Some((text_one_line(module, src), text(name, src)))
        }
        "generic_type" => ty(t.child_by_field_name("name")?, src),
        "lookup_type" => lookup(t, src),
        "union_type" => {
            let mut members = Vec::new();
            union_members(t, &mut members);
            let real: Vec<Node<'_>> = members
                .into_iter()
                .filter(|m| !is_nullish(*m, src))
                .collect();
            match real.as_slice() {
                [one] => ty(*one, src),
                _ => None,
            }
        }
        _ => None,
    }
}

/// An indexed access type `A["x"]`, `ns.A<T>["x"]["y"]`: the base type's
/// whole written path as the qualifier and the keys, each in brackets, as
/// the name (`("A", "[x]")`, `("ns.A", "[x][y]")`). Each key must be one
/// string literal that is a plain name; the base a written type.
fn lookup(t: Node<'_>, src: &[u8]) -> Option<Ty> {
    let mut keys = Vec::new();
    let mut cur = t;
    while cur.kind() == "lookup_type" {
        if cur.named_child_count() != 2 {
            return None;
        }
        keys.push(key(cur.named_child(1)?, src)?);
        cur = cur.named_child(0)?;
    }
    let (q, name) = ty(cur, src)?;
    if name.starts_with('[') {
        return None;
    }
    let base = if q.is_empty() {
        name
    } else {
        format!("{q}.{name}")
    };
    keys.reverse();
    let keys: String = keys.iter().map(|k| format!("[{k}]")).collect();
    Some((base, keys))
}

/// The plain name a literal key type `"x"` or `'x'` gives.
fn key(k: Node<'_>, src: &[u8]) -> Option<String> {
    if k.kind() != "literal_type" {
        return None;
    }
    let s = k.named_child(0).filter(|s| s.kind() == "string")?;
    let t = text(s, src);
    let inner = t
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| t.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))?;
    let plain = !inner.is_empty()
        && !inner.starts_with(|c: char| c.is_ascii_digit())
        && inner
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    plain.then(|| inner.to_owned())
}

/// Whether a property signature whose ancestors are `up` is a member of an
/// object type that is the whole value of a type alias (`type A = { .. }`).
fn alias_member(up: &[Node<'_>]) -> bool {
    let n = up.len();
    n >= 2 && up[n - 1].kind() == "object_type" && up[n - 2].kind() == "type_alias_declaration"
}

fn union_members<'t>(t: Node<'t>, out: &mut Vec<Node<'t>>) {
    let mut c = t.walk();
    for ch in t.named_children(&mut c) {
        if ch.kind() == "union_type" {
            union_members(ch, out);
        } else {
            out.push(ch);
        }
    }
}

fn is_nullish(t: Node<'_>, src: &[u8]) -> bool {
    matches!(t.kind(), "literal_type" | "predefined_type")
        && matches!(text(t, src).as_str(), "null" | "undefined")
}

/// The type `new Foo(..)` builds.
fn constructed(v: Node<'_>, src: &[u8]) -> Option<Ty> {
    if v.kind() != "new_expression" {
        return None;
    }
    let c = v.child_by_field_name("constructor")?;
    let t = match c.kind() {
        "identifier" => (String::new(), text(c, src)),
        "member_expression" => {
            let obj = c.child_by_field_name("object")?;
            let prop = c.child_by_field_name("property")?;
            if !matches!(obj.kind(), "identifier" | "member_expression") {
                return None;
            }
            (text_one_line(obj, src), text(prop, src))
        }
        _ => return None,
    };
    t.1.starts_with(|c: char| c.is_ascii_uppercase())
        .then_some(t)
}

/// The nearest enclosing named class of a node whose ancestors are `up`.
fn enclosing_class(up: &[Node<'_>], src: &[u8]) -> Option<Option<Ty>> {
    up.iter().rev().find(|p| is_class(p.kind())).map(|c| {
        c.child_by_field_name("name")
            .map(|n| (String::new(), text(n, src)))
    })
}

fn class(c: Node<'_>, src: &[u8], out: &mut Vec<RawBinding>) {
    let Some(body) = c.child_by_field_name("body") else {
        return;
    };
    let ty = c
        .child_by_field_name("name")
        .map(|n| (String::new(), text(n, src)));
    push(
        out,
        body.start_byte(),
        "this".to_owned(),
        line(body.start_position().row),
        ty,
        BindingKind::Param,
    );
}

fn field(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    if f.kind() != "property_signature" && !up.last().is_some_and(|p| p.kind() == "class_body") {
        return;
    }
    let Some(name) = f
        .child_by_field_name("name")
        .or_else(|| f.child_by_field_name("property"))
    else {
        return;
    };
    if !matches!(
        name.kind(),
        "property_identifier" | "private_property_identifier"
    ) {
        return;
    }
    let t = f
        .child_by_field_name("type")
        .and_then(|t| ty(t, src))
        .or_else(|| {
            f.child_by_field_name("value")
                .and_then(|v| constructed(v, src))
        });
    push_at(out, name, src, t, BindingKind::Field);
}

/// Whether parameter `p` is a constructor parameter property.
fn is_property(p: Node<'_>) -> bool {
    let mut c = p.walk();
    p.children(&mut c).any(|ch| {
        matches!(
            ch.kind(),
            "accessibility_modifier" | "readonly" | "override_modifier"
        )
    })
}

fn function(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let kind = f.kind();
    let parent = up.last().copied();
    // A function of its own `this` inside a class.
    let in_object = kind == "method_definition" && parent.is_some_and(|p| p.kind() == "object");
    let own_this = in_object
        || matches!(
            kind,
            "function_expression"
                | "function"
                | "generator_function"
                | "function_declaration"
                | "generator_function_declaration"
        );
    if own_this
        && let Some(class_ty) = enclosing_class(up, src)
        && let Some(body) = f.child_by_field_name("body")
    {
        push(
            out,
            body.start_byte(),
            "this".to_owned(),
            line(body.start_position().row),
            None,
            BindingKind::Param,
        );
        // Not a symbol: the binding sits in the enclosing scope, so the
        // class comes back after it.
        let symbol = matches!(
            kind,
            "function_declaration" | "generator_function_declaration"
        );
        if !symbol && class_ty.is_some() {
            push(
                out,
                f.end_byte().saturating_sub(1),
                "this".to_owned(),
                line_after(f),
                class_ty,
                BindingKind::Param,
            );
        }
    }
    params(f, up, src, out);
    // Where the body starts: the parameters of the function itself are the
    // bindings of its scope before this mark.
    if let Some(body) = f.child_by_field_name("body") {
        push(
            out,
            body.start_byte(),
            String::new(),
            line(body.start_position().row),
            None,
            BindingKind::Param,
        );
    }
    let named = match kind {
        "arrow_function" | "function_expression" | "function" | "generator_function" => parent
            .filter(|p| p.kind() == "variable_declarator")
            .and_then(|p| p.child_by_field_name("name"))
            .filter(|n| n.kind() == "identifier"),
        _ => None,
    };
    if !in_object {
        return_type(f, named, src, out);
    }
}

fn params(f: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    if let Some(p) = f.child_by_field_name("parameter") {
        // `x => ..`
        untyped(p, src, BindingKind::Param, out);
        return;
    }
    let Some(list) = f.child_by_field_name("parameters") else {
        return;
    };
    let ctor = f.kind() == "method_definition"
        && f.child_by_field_name("name")
            .is_some_and(|n| text(n, src) == "constructor");
    let class_body = up.last().filter(|p| p.kind() == "class_body");
    let mut typed = Vec::new();
    let mut c = list.walk();
    for p in list.named_children(&mut c) {
        match p.kind() {
            "required_parameter" | "optional_parameter" => {
                let Some(pat) = p.child_by_field_name("pattern") else {
                    continue;
                };
                if pat.kind() != "identifier" {
                    untyped(pat, src, BindingKind::Param, out);
                    continue;
                }
                let t = p.child_by_field_name("type").and_then(|t| ty(t, src));
                if ctor
                    && is_property(p)
                    && let Some(body) = class_body
                {
                    push(
                        out,
                        body.start_byte(),
                        text(pat, src),
                        line(pat.start_position().row),
                        t.clone(),
                        BindingKind::Field,
                    );
                }
                if t.is_some() {
                    typed.push(pat);
                }
                push_at(out, pat, src, t, BindingKind::Param);
            }
            _ => untyped(p, src, BindingKind::Param, out),
        }
    }
    for n in typed {
        push(
            out,
            f.end_byte().saturating_sub(1),
            text(n, src),
            line_after(f),
            None,
            BindingKind::Local,
        );
    }
}

/// The `Return` binding of `f`, named by its `name` field or `named`.
fn return_type(f: Node<'_>, named: Option<Node<'_>>, src: &[u8], out: &mut Vec<RawBinding>) {
    let (Some(name), Some(t)) = (
        named.or_else(|| f.child_by_field_name("name")),
        f.child_by_field_name("return_type"),
    ) else {
        return;
    };
    if !matches!(name.kind(), "identifier" | "property_identifier") {
        return;
    }
    let Some(ty) = ty(t, src) else {
        return;
    };
    push(
        out,
        t.start_byte(),
        text(name, src),
        line(t.start_position().row),
        Some(ty),
        BindingKind::Return,
    );
}

/// Whether a declarator whose ancestors are `up` is a module-level
/// declaration: its statement is in the program, directly or under
/// `export`.
fn top_level(up: &[Node<'_>]) -> bool {
    let n = up.len();
    match n.checked_sub(2).map(|i| up[i].kind()) {
        Some("program") => true,
        Some("export_statement") => n >= 3 && up[n - 3].kind() == "program",
        _ => false,
    }
}

fn declarator(d: Node<'_>, up: &[Node<'_>], src: &[u8], out: &mut Vec<RawBinding>) {
    let Some(name) = d.child_by_field_name("name") else {
        return;
    };
    let Some(&stmt) = up.last() else {
        return;
    };
    if !matches!(stmt.kind(), "lexical_declaration" | "variable_declaration") {
        return;
    }
    // The statement, with `export` when it has one.
    let outer = match up.len().checked_sub(2).map(|i| up[i]) {
        Some(e) if e.kind() == "export_statement" => e,
        _ => stmt,
    };
    // Just after the statement (a top-level one is marked as such by the
    // caller: it is a symbol itself, and its name is the module's).
    let at = outer.end_byte();
    if name.kind() != "identifier" {
        let mut names = Vec::new();
        pattern_names(name, &mut names);
        for n in names {
            push(
                out,
                at,
                text(n, src),
                line(n.start_position().row),
                None,
                BindingKind::Local,
            );
        }
        return;
    }
    let typed = match d.child_by_field_name("type").and_then(|t| ty(t, src)) {
        Some(t) => Some((t, BindingKind::Local)),
        None => d
            .child_by_field_name("value")
            .and_then(|v| constructed(v, src))
            .map(|t| (t, BindingKind::Constructed)),
    };
    let Some((t, kind)) = typed else {
        push(
            out,
            at,
            text(name, src),
            line(name.start_position().row),
            None,
            BindingKind::Local,
        );
        return;
    };
    push(
        out,
        at,
        text(name, src),
        line(stmt.end_position().row),
        Some(t),
        kind,
    );
    // Block scoped in a nested block: unknown again after it.
    if stmt.kind() == "lexical_declaration"
        && let Some(&block) = up.len().checked_sub(2).map(|i| &up[i])
        && block.kind() != "program"
        && block.kind() != "export_statement"
        && !(block.kind() == "statement_block"
            && up
                .len()
                .checked_sub(3)
                .is_some_and(|i| is_function(up[i].kind())))
    {
        push(
            out,
            block.end_byte().saturating_sub(1),
            text(name, src),
            line_after(block),
            None,
            BindingKind::Local,
        );
    }
}
