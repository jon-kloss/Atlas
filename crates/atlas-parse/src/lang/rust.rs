//! Rust: the first language with full support.
//!
//! - `exported` is a plain `pub` (not `pub(crate)` or other restricted forms).
//! - `test` is an attribute whose path ends in `test` on the item
//!   (`#[test]`, `#[tokio::test]`), `#[cfg(test)]` on the item, or
//!   `#[cfg(test)]` on any enclosing item (such as `mod tests`).
//! - File-level `#![cfg(test)]` and standalone test functions mark the
//!   file. Inline test modules mark their symbols. A `cfg(not(test))`
//!   guard rules out both kinds of evidence within its scope.
//! - The doc comment is the run of outer doc comments (`///`, `/** */`)
//!   before the item, attributes and plain comments between them allowed.
//!   tree-sitter places attributes and comments before an item as its
//!   siblings, so they are outside the definition span.
//! - `macro_rules!` definitions and anything inside a macro invocation are
//!   not symbols (SDD 21: parsed as written). A macro-generated `#[test]`
//!   therefore supplies no inline test origin, even in a cfg(test) module.
//!
//! References (`queries/rust/refs.scm`):
//! - Imports: one per leaf of a `use` tree, with the path before the leaf in
//!   `module` (`use a::{b, c::d as e}` gives `a` with `b` and `a::c` with
//!   `d as e`); `self` in a list imports the module itself (`use a::b::{self}`
//!   is `a` with `b`); `*` is `Glob` with no names. A `use` visible beyond
//!   its module (`pub`, `pub(crate)`, `pub(super)`, not `pub(self)`) is
//!   `ReExport`, a glob one too, with no names. `mod m;` is `ModDecl` with
//!   module `m`; `extern crate x as y;` is `Named` (`ReExport` when visible
//!   as above), `x` as `y`, with an empty module. Paths lose their
//!   whitespace.
//! - Calls: the last segment of the function path or the method name; the
//!   qualifier is the path (`a::b`) or the receiver (`self.x`) as written,
//!   except that the arguments of calls inside it are written `()`, so a
//!   chain fits the qualifier cap (`a.b(x).c(y).d()` has qualifier
//!   `a.b().c()` for `d`). A call qualifier longer than the cap is cut and
//!   ends in `...`.
//!   Tuple struct and variant constructors (`Some(x)`) are calls as written.
//! - Type uses: every type name in signatures, fields, annotations, struct
//!   expressions and patterns, casts, bounds, generic arguments and `impl`
//!   headers; not definition names, a generic parameter of an enclosing item
//!   or bare `Self`. Primitive types are other nodes and never match.
//! - Inherit: `impl Trait for Type` names the trait with the implementing
//!   type, without generic arguments, as its qualifier (the source of the
//!   edge may be defined in another file); a supertrait names the trait with
//!   its path as the qualifier. A trait in those positions is not also a
//!   type use.
//! - Macro invocations and `macro_rules!` bodies: their token trees are
//!   read as written, never expanded (SDD 21), by [`macro_refs`]. Inside a
//!   token tree a path (`a::b::f`, `$crate::f`, written `crate::f`)
//!   followed by `(...)` is a call, qualified by the path before its last
//!   segment; `.f(...)` is a call qualified by the receiver tokens before the
//!   dot, the arguments of calls in it written `()`. A CamelCase name (an
//!   upper-case first letter and a lower-case letter, not `Self`) is a type
//!   use where a type would stand: before `{...}` (a struct expression) or
//!   `<`, or after `:`, `as`, `&`, `mut`, `dyn`, `impl`, `->`, `<`, or `,`
//!   inside angle brackets. Not type uses there: `None`, `Some`, `Ok`,
//!   `Err`; a two-CamelCase path such as `Kind::Unit` that is not before
//!   `{` or `<` (a value); the trait of `impl Trait for`; a generic
//!   parameter of an enclosing item. A name right after `fn`, `struct`,
//!   `enum`, `union`, `trait`, `type`, `mod`, `const`, `static` or `let` is
//!   defined, not used. A name before `!` is a macro and not a reference;
//!   metavariables (`$x`) other than `$crate` are never names. Invocations
//!   are counted.

use atlas_core::refs::cap_qualifier;
use atlas_core::{Import, ImportForm, ImportedName, Lang, RefKind, Reference};
use tree_sitter::Node;

use super::{
    FileState, Generics, LangSpec, RawImport, RefMatch, RefState, ScopeName, one_line,
    qualifier_text, text, text_one_line,
};
use crate::{Span, Symbol};

pub static SPEC: LangSpec = LangSpec {
    lang: Lang::Rust,
    language: || tree_sitter_rust::LANGUAGE.into(),
    symbols_query: include_str!("../../queries/rust/symbols.scm"),
    separator: "::",
    scope_name,
    decorate,
    skip: |_, _, _| false,
    scan_file: |root, src, file| {
        // A test-only file can have no symbols (for example, only imports).
        file.has_test_marker = inner_cfg(root, src, file) == TestCfg::Required;
    },
    refs_query: Some(include_str!("../../queries/rust/refs.scm")),
    imports,
    refine,
    macro_refs: Some(macro_refs),
};

/// `impl Foo` is `Foo`, `impl<T> Foo<T>` is `Foo`, `impl Trait for Foo` is
/// `<Foo as Trait>`; the members' parent is `Foo` when the file defines it.
/// An inline module is its name.
fn scope_name(scope: Node<'_>, name: Node<'_>, src: &[u8]) -> ScopeName {
    if scope.kind() != "impl_item" {
        return super::plain_scope_name(scope, name, src);
    }
    let base = impl_type_base(name, src);
    let ty = base.clone().unwrap_or_else(|| text_one_line(name, src));
    let display = match scope.child_by_field_name("trait") {
        Some(t) => format!("<{ty} as {}>", text_one_line(t, src)),
        None => ty,
    };
    ScopeName {
        display,
        link: base,
    }
}

/// The implementing type of an `impl` without generic arguments: `Foo` for
/// `Foo<T>`, `a::Foo`; `None` for other type forms (`&Foo`, `[T]`).
fn impl_type_base(ty: Node<'_>, src: &[u8]) -> Option<String> {
    match ty.kind() {
        "type_identifier" | "scoped_type_identifier" => Some(text_one_line(ty, src)),
        "generic_type" => ty
            .child_by_field_name("type")
            .map(|t| text_one_line(t, src)),
        _ => None,
    }
}

/// Items whose `name` field is a type name being defined, not used.
const TYPE_DEFINITIONS: &[&str] = &[
    "struct_item",
    "enum_item",
    "union_item",
    "trait_item",
    "type_item",
    "associated_type",
    "type_parameter",
];

fn refine(m: &RefMatch<'_>, src: &[u8], state: &mut RefState) -> Option<String> {
    match m.kind {
        RefKind::Inherit if m.node.kind() == "impl_item" => {
            let ty = m.qualifier?;
            Some(impl_type_base(ty, src).unwrap_or_else(|| text_one_line(ty, src)))
        }
        RefKind::TypeUse => {
            let n = m.node;
            if n.kind() == "call_expression" {
                // `Alias::f()`: the one-segment qualifier is kept as a type
                // use only when it names a `type` alias in scope (bug #414).
                return alias_in_scope(m.name, src, state).then(String::new);
            }
            if n.kind() == "type_identifier" && !keep_bare_type(n, src, state) {
                return None;
            }
            if in_trait_position(n) {
                return None;
            }
            Some(
                m.qualifier
                    .map_or_else(String::new, |q| qualifier_text(q, src)),
            )
        }
        RefKind::Call => Some(
            m.qualifier
                .map_or_else(String::new, |q| call_qualifier(q, src)),
        ),
        _ => Some(
            m.qualifier
                .map_or_else(String::new, |q| qualifier_text(q, src)),
        ),
    }
}

/// The qualifier of a call with the argument lists of the calls inside it
/// written `()`; otherwise as [`qualifier_text`]. When the text on one line
/// is longer than the qualifier cap, it is cut and ends in `...`, so a cut
/// chain never reads as a shorter whole one (`a.b().c()` cut after `b()`).
fn call_qualifier(q: Node<'_>, src: &[u8]) -> String {
    use atlas_core::refs::MAX_QUALIFIER_BYTES;
    /// The most source bytes read: far more than any qualifier that fits
    /// the cap once whitespace and arguments are dropped.
    const RAW_LIMIT: usize = 16 * 1024;
    let stop = q.start_byte().saturating_add(RAW_LIMIT).min(q.end_byte());
    let mut raw: Vec<u8> = Vec::new();
    let mut at = q.start_byte();
    let mut cursor = q.walk();
    'walk: loop {
        let n = cursor.node();
        // `arguments` of a `call_expression` (the cursor's field name,
        // since `Node::parent` searches down from the root).
        let args = n.kind() == "arguments" && cursor.field_name() == Some("arguments");
        if args && n.end_byte() <= stop {
            raw.extend_from_slice(&src[at..n.start_byte()]);
            raw.extend_from_slice(b"()");
            at = n.end_byte();
        } else if !args && n.start_byte() < stop && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.node() == q {
                break 'walk;
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    // The rest up to `stop`, ending on a character boundary.
    let mut end = stop.max(at);
    while end > at && end < src.len() && (src[end] & 0xC0) == 0x80 {
        end -= 1;
    }
    raw.extend_from_slice(&src[at..end]);
    let cut = end < q.end_byte();
    let line = one_line(&raw, MAX_QUALIFIER_BYTES + 4);
    let text = String::from_utf8_lossy(&line);
    if !cut && text.len() <= MAX_QUALIFIER_BYTES {
        return text.into_owned();
    }
    let mut k = text.len().min(MAX_QUALIFIER_BYTES - 3);
    while !text.is_char_boundary(k) {
        k -= 1;
    }
    let mut out = text[..k].to_owned();
    out.push_str("...");
    out
}

/// Whether a bare `type_identifier` is a type use: not the name of a
/// scoped type (that has its own match), not a definition name, not `Self`
/// and not a generic parameter of an enclosing item.
fn keep_bare_type(n: Node<'_>, src: &[u8], state: &mut RefState) -> bool {
    let name = &src[n.byte_range()];
    if name == b"Self" {
        return false;
    }
    if let Some(p) = n.parent() {
        if p.kind() == "scoped_type_identifier" && p.child_by_field_name("name") == Some(n) {
            return false;
        }
        if TYPE_DEFINITIONS.contains(&p.kind()) && p.child_by_field_name("name") == Some(n) {
            return false;
        }
    }
    // `Node::parent` searches down from the root, so walking up from every
    // type would cost depth squared: the file's generic parameters are
    // gathered once instead, and only a name some item declares is checked
    // against the items that hold this node.
    let g = state.generics.get_or_insert_with(|| generics(n, src));
    let Ok(name) = std::str::from_utf8(name) else {
        return true;
    };
    if !g.names.contains(name) {
        return true;
    }
    let at = n.start_byte();
    !g.owners
        .iter()
        .any(|(s, e, names)| (*s..*e).contains(&at) && names.iter().any(|x| x == name))
}

/// Whether `n` (a call's one-segment path qualifier) names a `type` alias
/// declared in a block, module body or file that holds it, with no inline
/// module between the two.
fn alias_in_scope(n: Node<'_>, src: &[u8], state: &mut RefState) -> bool {
    let g = state.generics.get_or_insert_with(|| generics(n, src));
    let name = &src[n.byte_range()];
    let at = n.start_byte();
    g.aliases.iter().any(|(a, s, e)| {
        a.as_bytes() == name
            && (*s..*e).contains(&at)
            && !g
                .modules
                .iter()
                .any(|&(ms, me)| *s < ms && me <= *e && (ms..me).contains(&at))
    })
}

/// Every generic parameter list in the file that holds `n`, and every
/// `type` alias with the range that declares it, by one walk.
pub(super) fn generics(n: Node<'_>, src: &[u8]) -> Generics {
    let mut root = n;
    while let Some(p) = root.parent() {
        root = p;
    }
    let mut g = Generics::default();
    let mut c = root.walk();
    'walk: loop {
        if c.field_name() == Some("type_parameters") {
            let params = c.node();
            let names = generic_names(params, src);
            if !names.is_empty()
                && let Some(owner) = params.parent()
            {
                g.names.extend(names.iter().cloned());
                g.owners.push((owner.start_byte(), owner.end_byte(), names));
            }
        }
        // Not an associated type of an `impl` (only `Self::Item` names it).
        if c.node().kind() == "type_item"
            && let (Some(name), Some(holder)) =
                (c.node().child_by_field_name("name"), c.node().parent())
            && !(holder.kind() == "declaration_list"
                && holder
                    .parent()
                    .is_some_and(|p| matches!(p.kind(), "impl_item" | "trait_item")))
        {
            g.aliases
                .push((text(name, src), holder.start_byte(), holder.end_byte()));
        }
        if c.node().kind() == "mod_item"
            && let Some(body) = c.node().child_by_field_name("body")
        {
            g.modules.push((body.start_byte(), body.end_byte()));
        }
        if c.goto_first_child() {
            continue;
        }
        while !c.goto_next_sibling() {
            if !c.goto_parent() {
                break 'walk;
            }
        }
    }
    g
}

/// The type parameter names a `type_parameters` node declares.
fn generic_names(params: Node<'_>, src: &[u8]) -> Vec<String> {
    let mut c = params.walk();
    params
        .named_children(&mut c)
        .filter(|p| p.kind() == "type_parameter")
        .filter_map(|p| p.child_by_field_name("name"))
        .map(|n| text(n, src))
        .collect()
}

/// A type that is the trait of an `impl ... for` or a supertrait bound:
/// the inherit record covers it.
fn in_trait_position(n: Node<'_>) -> bool {
    let mut m = n;
    if let Some(p) = m.parent()
        && p.kind() == "generic_type"
        && p.child_by_field_name("type") == Some(m)
    {
        m = p;
    }
    let Some(p) = m.parent() else {
        return false;
    };
    match p.kind() {
        "impl_item" => p.child_by_field_name("trait") == Some(m),
        "trait_bounds" => p.parent().is_some_and(|t| {
            t.kind() == "trait_item" && t.child_by_field_name("bounds") == Some(p)
        }),
        _ => false,
    }
}

/// [`LangSpec::macro_refs`] for Rust: the references a macro invocation's
/// arguments, or a `macro_rules!` definition's bodies, hold as written (rules
/// in the module documentation).
fn macro_refs(node: Node<'_>, src: &[u8], state: &mut RefState, out: &mut Vec<(usize, Reference)>) {
    let mut c = node.walk();
    let mut trees = Vec::new();
    match node.kind() {
        "macro_invocation" => {
            trees.extend(node.children(&mut c).filter(|t| t.kind() == "token_tree"));
        }
        "macro_definition" => {
            for rule in node.children(&mut c) {
                trees.extend(rule.child_by_field_name("right"));
            }
        }
        _ => {}
    }
    let start = out.len();
    // An explicit stack, not recursion: token trees can nest without limit.
    while let Some(t) = trees.pop() {
        scan_tokens(
            t,
            src,
            out,
            &mut trees,
            &mut state.mentions,
            &mut state.bare_mentions,
        );
    }
    // A type name that is a generic parameter of an enclosing item is not a
    // type use, as outside macros.
    let mut k = start;
    while k < out.len() {
        let (at, r) = &out[k];
        if r.kind == RefKind::TypeUse && is_generic_at(*at, &r.name, node, src, state) {
            out.swap_remove(k);
        } else {
            k += 1;
        }
    }
}

/// Whether `name` at byte `at` is a generic parameter of an item holding it.
fn is_generic_at(at: usize, name: &str, n: Node<'_>, src: &[u8], state: &mut RefState) -> bool {
    let g = state.generics.get_or_insert_with(|| generics(n, src));
    g.names.contains(name)
        && g.owners
            .iter()
            .any(|(s, e, names)| (*s..*e).contains(&at) && names.iter().any(|x| x == name))
}

/// Whether a token can be a segment of a path inside a token tree.
fn is_segment(k: &str) -> bool {
    matches!(
        k,
        "identifier" | "self" | "super" | "crate" | "metavariable"
    )
}

/// Keywords whose next name is being defined, not used.
fn defines(k: &str) -> bool {
    matches!(
        k,
        "fn" | "struct"
            | "enum"
            | "union"
            | "trait"
            | "type"
            | "mod"
            | "const"
            | "static"
            | "let"
            | "macro_rules!"
    )
}

/// Prelude values that read like type names.
const VALUES: &[&[u8]] = &[b"None", b"Some", b"Ok", b"Err"];

/// A token tree's opening delimiter: `(`, `[` or `{`.
fn opens(t: Node<'_>) -> Option<&'static str> {
    if t.kind() != "token_tree" {
        return None;
    }
    t.child(0).map(|d| d.kind()).and_then(|k| match k {
        "(" => Some("("),
        "[" => Some("["),
        "{" => Some("{"),
        _ => None,
    })
}

/// A path segment as the resolver reads it: `$crate` is `crate`.
fn segment_text(t: Node<'_>, src: &[u8]) -> String {
    let s = text(t, src);
    if s == "$crate" { "crate".to_owned() } else { s }
}

/// CamelCase: an ASCII upper-case first letter and a lower-case letter
/// somewhere (not `FOO`, not `T`), and not `Self`.
fn camel(name: &[u8]) -> bool {
    name.first().is_some_and(u8::is_ascii_uppercase)
        && name.iter().any(u8::is_ascii_lowercase)
        && name != b"Self"
}

/// Scan the children of one token tree or token repetition; the nested
/// ones are pushed on `nested` for the caller.
fn scan_tokens<'t>(
    tree: Node<'t>,
    src: &[u8],
    out: &mut Vec<(usize, Reference)>,
    nested: &mut Vec<Node<'t>>,
    mentions: &mut Vec<String>,
    bare_mentions: &mut Vec<(usize, String)>,
) {
    let mut c = tree.walk();
    let toks: Vec<Node<'t>> = tree.children(&mut c).collect();
    // Depth of angle brackets opened after a type name, so that a `,`
    // inside them is a type position.
    let mut angle = 0usize;
    let mut starts = std::collections::HashMap::new();
    let mut i = 0usize;
    while i < toks.len() {
        let t = toks[i];
        match t.kind() {
            "token_tree" | "token_repetition" => {
                nested.push(t);
                i += 1;
                continue;
            }
            ">" => angle = angle.saturating_sub(1),
            ">>" => angle = angle.saturating_sub(2),
            _ => {}
        }
        if !is_segment(t.kind()) || (t.kind() == "metavariable" && text(t, src) != "$crate") {
            // A metavariable starts no path, but `$x.f()` still reads as a
            // method call, through the receiver.
            i += 1;
            continue;
        }
        // The path from `i`: segments joined by `::`, and turbofishes.
        let start = i;
        let mut segs = vec![i];
        let mut j = i + 1;
        while j + 1 < toks.len() && toks[j].kind() == "::" {
            let n = toks[j + 1];
            if n.kind() == "<" {
                // A turbofish: the path may go on after it (`Vec::<u8>::new`).
                j = skip_angles(&toks, j + 1);
                continue;
            }
            if !is_segment(n.kind()) {
                break;
            }
            segs.push(j + 1);
            j += 2;
        }
        let next = toks.get(j).copied();
        let prev = start.checked_sub(1).map(|p| toks[p].kind());
        if next.is_some_and(|n| n.kind() == "!") {
            // A macro name.
            i = j + 1;
            continue;
        }
        if prev.is_some_and(defines) {
            // A definition's name (`fn spawn(..)`, `struct Foo {..}`).
            i = j;
            continue;
        }
        let method = prev == Some(".");
        let last = toks[segs[segs.len() - 1]];
        let qualifier = |segs: &[usize]| {
            segs.iter()
                .map(|&k| segment_text(toks[k], src))
                .collect::<Vec<_>>()
                .join("::")
        };
        let name = &src[last.byte_range()];
        // Mentions (bug #395), as outside macros: a method called on a
        // value, and a name or path written as a value between separators
        // (`f(a, m::b)`, `x = c;`).
        let value_before = matches!(prev, None | Some("(" | "[" | "," | "=" | "=>" | "return"));
        let value_after = next.is_none_or(|n| matches!(n.kind(), "," | ")" | "]" | ";" | "}"));
        if last.kind() == "identifier" {
            let m = String::from_utf8_lossy(name).into_owned();
            if method && next.and_then(opens) == Some("(") {
                mentions.push(m);
            } else if !method && value_before && value_after {
                if segs.len() > 1 {
                    mentions.push(m);
                } else {
                    bare_mentions.push((last.start_byte(), m));
                }
            }
        }
        if next.and_then(opens) == Some("(") && last.kind() == "identifier" {
            let q = if method {
                receiver(&toks, start - 1, src, &mut starts)
            } else {
                qualifier(&segs[..segs.len() - 1])
            };
            push_ref(out, RefKind::Call, last, src, &q);
        } else if !method && last.kind() == "identifier" && camel(name) && !VALUES.contains(&name) {
            let after = next.map(|n| (n.kind(), opens(n)));
            let generic = matches!(after, Some(("<", _)));
            let before_type = generic || matches!(after, Some((_, Some("{"))));
            let after_type = matches!(
                prev,
                Some(":" | "as" | "&" | "mutable_specifier" | "dyn" | "impl" | "->" | "<")
            ) || (prev == Some(",") && angle > 0);
            // `Kind::Unit` after `:` or `&` is a value (an enum variant or
            // associated constant), not a type: two CamelCase segments.
            let variant = segs.len() >= 2
                && camel(&src[toks[segs[segs.len() - 2]].byte_range()])
                && !before_type;
            // `impl Trait for T`: the trait is no type use, as outside macros.
            let trait_of_impl = prev == Some("impl") && next.is_some_and(|n| n.kind() == "for");
            if (before_type || after_type) && !variant && !trait_of_impl {
                push_ref(
                    out,
                    RefKind::TypeUse,
                    last,
                    src,
                    &qualifier(&segs[..segs.len() - 1]),
                );
            }
            if generic {
                angle += 1;
                j += 1;
            }
        }
        i = j;
    }
}

/// The index after the angle brackets that open at `toks[open]`.
fn skip_angles(toks: &[Node<'_>], open: usize) -> usize {
    let mut depth = 0i32;
    let mut k = open;
    while k < toks.len() {
        match toks[k].kind() {
            "<" => depth += 1,
            ">" => depth -= 1,
            ">>" => depth -= 2,
            _ => {}
        }
        k += 1;
        if depth <= 0 {
            break;
        }
    }
    k
}

/// The receiver of a method call whose `.` is `toks[dot]`: the tokens
/// before it back to the start of the chain, as written without spaces,
/// with call arguments written `()`. Like a call qualifier outside macros,
/// one longer than the cap is cut at the end and ends in `...`. `starts`
/// holds the chain start found for each earlier `.`, so a long chain is
/// walked once, not once per call.
fn receiver(
    toks: &[Node<'_>],
    dot: usize,
    src: &[u8],
    starts: &mut std::collections::HashMap<usize, usize>,
) -> String {
    use atlas_core::refs::MAX_QUALIFIER_BYTES;
    // Walk back to the start of the chain, by index only.
    let mut k = dot;
    let mut first = dot;
    while k > 0 {
        let t = toks[k - 1];
        if t.kind() == "."
            && let Some(&s) = starts.get(&(k - 1))
        {
            first = s;
            break;
        }
        let ok = match t.kind() {
            "." | "::" | "?" => true,
            "token_tree" => {
                let called = k >= 2 && is_segment(toks[k - 2].kind());
                called || first == dot
            }
            k2 if is_segment(k2) => true,
            _ => first == dot,
        };
        if !ok {
            break;
        }
        first = k - 1;
        k -= 1;
        let joiner = matches!(t.kind(), "." | "::" | "?" | "token_tree");
        // A literal or other token heads the chain; two names in a row are
        // two expressions, not one chain.
        if !joiner && !is_segment(t.kind()) {
            break;
        }
        if !joiner && k > 0 && !matches!(toks[k - 1].kind(), "." | "::") {
            break;
        }
    }
    starts.insert(dot, first);
    // Write it forward, up to the cap.
    let mut out = String::new();
    let mut cut = false;
    for (n, &t) in toks[first..dot].iter().enumerate() {
        let part = match t.kind() {
            "token_tree"
                if n > 0 && is_segment(toks[first + n - 1].kind()) && opens(t) == Some("(") =>
            {
                "()".to_owned()
            }
            "token_tree" => super::one_line_capped(&src[t.byte_range()]),
            k2 if is_segment(k2) => segment_text(t, src),
            "." | "::" | "?" => t.kind().to_owned(),
            _ => super::one_line_capped(&src[t.byte_range()]),
        };
        if out.len() + part.len() > MAX_QUALIFIER_BYTES {
            cut = true;
            break;
        }
        out.push_str(&part);
    }
    if cut {
        let mut end = out.len().min(MAX_QUALIFIER_BYTES - 3);
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push_str("...");
    }
    out
}

fn push_ref(out: &mut Vec<(usize, Reference)>, kind: RefKind, name: Node<'_>, src: &[u8], q: &str) {
    let p = name.start_position();
    let u = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
    out.push((
        name.start_byte(),
        Reference {
            kind,
            name: text(name, src),
            qualifier: cap_qualifier(q).to_owned(),
            scope: None,
            line: u(p.row + 1),
            col: u(p.column),
        },
    ));
}

/// See the module documentation for what each import node gives.
fn imports(node: Node<'_>, src: &[u8], out: &mut Vec<RawImport>) {
    match node.kind() {
        "mod_item" => {
            if let Some(n) = node.child_by_field_name("name") {
                push(out, n, path_text(n, src), ImportForm::ModDecl, Vec::new());
            }
        }
        "extern_crate_declaration" => {
            if let Some(n) = node.child_by_field_name("name") {
                let names = vec![ImportedName {
                    name: path_text(n, src),
                    alias: node.child_by_field_name("alias").map(|a| path_text(a, src)),
                }];
                let form = if exported(node, src) {
                    ImportForm::ReExport
                } else {
                    ImportForm::Named
                };
                push(out, n, String::new(), form, names);
            }
        }
        "use_declaration" => {
            let re_export = exported(node, src);
            if let Some(arg) = node.child_by_field_name("argument") {
                use_tree(arg, "", re_export, src, out);
            }
        }
        _ => {}
    }
}

fn push(
    out: &mut Vec<RawImport>,
    at: Node<'_>,
    module: String,
    form: ImportForm,
    names: Vec<ImportedName>,
) {
    out.push(RawImport {
        at: at.start_byte(),
        import: Import {
            module,
            form,
            level: 0,
            names,
            scope: None,
            line: u32::try_from(at.start_position().row + 1).unwrap_or(u32::MAX),
        },
    });
}

/// A `use` or `extern crate` visible beyond its own module: any
/// visibility but `pub(self)` and `pub(in self)`.
fn exported(item: Node<'_>, src: &[u8]) -> bool {
    let mut c = item.walk();
    item.children(&mut c)
        .filter(|n| n.kind() == "visibility_modifier")
        .any(|n| !matches!(path_text(n, src).as_str(), "pub(self)" | "pub(inself)"))
}

/// A path as written, without whitespace (`a :: b` is `a::b`).
fn path_text(n: Node<'_>, src: &[u8]) -> String {
    let t = text(n, src);
    if t.bytes().any(|b| b.is_ascii_whitespace()) {
        t.split_whitespace().collect()
    } else {
        t
    }
}

fn join(prefix: &str, path: &str) -> String {
    match (prefix.is_empty(), path.is_empty()) {
        (true, _) => path.to_owned(),
        (_, true) => prefix.to_owned(),
        _ => format!("{prefix}::{path}"),
    }
}

/// One `use` tree under `prefix` (the path of the enclosing lists).
fn use_tree(n: Node<'_>, prefix: &str, re_export: bool, src: &[u8], out: &mut Vec<RawImport>) {
    let named = if re_export {
        ImportForm::ReExport
    } else {
        ImportForm::Named
    };
    match n.kind() {
        "use_list" => {
            let mut c = n.walk();
            let items: Vec<Node<'_>> = n
                .named_children(&mut c)
                .filter(|i| !i.kind().ends_with("comment"))
                .collect();
            for i in items {
                use_tree(i, prefix, re_export, src, out);
            }
        }
        "scoped_use_list" => {
            let path = n
                .child_by_field_name("path")
                .map_or_else(String::new, |p| path_text(p, src));
            if let Some(list) = n.child_by_field_name("list") {
                use_tree(list, &join(prefix, &path), re_export, src, out);
            }
        }
        "use_wildcard" => {
            let mut c = n.walk();
            let path = n
                .named_children(&mut c)
                .find(|p| !p.kind().ends_with("comment"))
                .map_or_else(String::new, |p| path_text(p, src));
            let form = if re_export {
                ImportForm::ReExport
            } else {
                ImportForm::Glob
            };
            push(out, n, join(prefix, &path), form, Vec::new());
        }
        "use_as_clause" => {
            if let Some(path) = n.child_by_field_name("path") {
                let alias = n.child_by_field_name("alias").map(|a| path_text(a, src));
                leaf(path, prefix, alias, named, src, out);
            }
        }
        _ => leaf(n, prefix, None, named, src, out),
    }
}

/// One imported name: `path` is an identifier, a keyword segment or a
/// scoped identifier whose last segment is the name.
fn leaf(
    path: Node<'_>,
    prefix: &str,
    alias: Option<String>,
    form: ImportForm,
    src: &[u8],
    out: &mut Vec<RawImport>,
) {
    let (mut module, name_node) = match path.kind() {
        "scoped_identifier" => {
            let Some(name) = path.child_by_field_name("name") else {
                return;
            };
            let head = path
                .child_by_field_name("path")
                .map_or_else(String::new, |p| path_text(p, src));
            (join(prefix, &head), name)
        }
        _ => (prefix.to_owned(), path),
    };
    let mut name = path_text(name_node, src);
    // `self` in a list imports the module the list is in.
    if name == "self" && !module.is_empty() {
        match module.rsplit_once("::") {
            Some((m, last)) => {
                name = last.to_owned();
                module = m.to_owned();
            }
            None => {
                name = std::mem::take(&mut module);
            }
        }
    }
    push(
        out,
        name_node,
        module,
        form,
        vec![ImportedName { name, alias }],
    );
}

fn decorate(def: Node<'_>, src: &[u8], sym: &mut Symbol, file: &mut FileState) {
    sym.exported = has_plain_pub(def, src) || in_pub_trait(def, src);
    sym.doc = doc_span(def, src);
    let own = attrs(def, src);
    let mut cfg = own.cfg;
    for p in std::iter::successors(def.parent(), |p| p.parent()) {
        if p.kind().ends_with("_item") {
            cfg = cfg.max(attrs(p, src).cfg);
        } else if matches!(p.kind(), "source_file" | "declaration_list") {
            cfg = cfg.max(inner_cfg(p, src, file));
        }
    }
    sym.test = cfg == TestCfg::Required || (cfg == TestCfg::Either && own.test);
    if own.test && cfg == TestCfg::Either && is_function(def) {
        file.has_test_marker = true;
    }
}

fn is_function(n: Node<'_>) -> bool {
    n.kind() == "function_item"
}

fn has_plain_pub(def: Node<'_>, src: &[u8]) -> bool {
    let mut c = def.walk();
    def.named_children(&mut c)
        .any(|n| n.kind() == "visibility_modifier" && &src[n.byte_range()] == b"pub")
}

/// A member of a trait is public when the trait is: trait members cannot
/// carry their own `pub`.
fn in_pub_trait(def: Node<'_>, src: &[u8]) -> bool {
    def.parent()
        .filter(|p| p.kind() == "declaration_list")
        .and_then(|p| p.parent())
        .is_some_and(|t| t.kind() == "trait_item" && has_plain_pub(t, src))
}

/// Guards on an item and its ancestors all apply. Take the strongest:
/// exclusion wins even over a nested positive guard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TestCfg {
    #[default]
    Either,
    Required,
    Excluded,
}

/// Read inner attributes once per file or module body. Scanning all the
/// siblings for each member would be quadratic (issue #162).
fn inner_cfg(n: Node<'_>, src: &[u8], file: &mut FileState) -> TestCfg {
    *file.container_memo.entry(n.id()).or_insert_with(|| {
        let mut out = Attrs::default();
        let mut c = n.walk();
        for a in n
            .named_children(&mut c)
            .filter(|i| i.kind() == "inner_attribute_item")
            .filter_map(attribute)
        {
            read_attribute(a, src, &mut out);
        }
        out.cfg
    })
}

/// Recognise direct test and not(test) predicates, including terms of
/// all(...). Nested token trees and string literals stay single tokens.
fn test_cfg(args: Node<'_>, src: &[u8]) -> TestCfg {
    fn tokens(tree: Node<'_>) -> Vec<Node<'_>> {
        let mut c = tree.walk();
        let mut items: Vec<_> = tree
            .children(&mut c)
            .filter(|t| !t.is_extra() && !matches!(t.kind(), "(" | ")"))
            .collect();
        if items.last().is_some_and(|t| t.kind() == ",") {
            items.pop();
        }
        items
    }
    let predicate = |term: &[Node<'_>]| match term {
        [id] if &src[id.byte_range()] == b"test" => TestCfg::Required,
        [id, arg] if &src[id.byte_range()] == b"not" && opens(*arg) == Some("(") => {
            match tokens(*arg).as_slice() {
                [name] if &src[name.byte_range()] == b"test" => TestCfg::Excluded,
                _ => TestCfg::Either,
            }
        }
        _ => TestCfg::Either,
    };
    match tokens(args).as_slice() {
        [id, list] if &src[id.byte_range()] == b"all" && opens(*list) == Some("(") => tokens(*list)
            .split(|t| t.kind() == ",")
            .map(predicate)
            .max()
            .unwrap_or_default(),
        term => predicate(term),
    }
}

#[derive(Default)]
struct Attrs {
    /// An attribute whose path ends in `test`.
    test: bool,
    cfg: TestCfg,
}

/// A comment between `[` and the path is also a named child.
fn attribute(n: Node<'_>) -> Option<Node<'_>> {
    let mut c = n.walk();
    n.named_children(&mut c).find(|a| a.kind() == "attribute")
}

/// The outer attributes written before `item`.
fn attrs(item: Node<'_>, src: &[u8]) -> Attrs {
    let mut out = Attrs::default();
    let mut prev = item.prev_sibling();
    while let Some(n) = prev {
        match n.kind() {
            "attribute_item" => {
                if let Some(a) = attribute(n) {
                    read_attribute(a, src, &mut out);
                }
            }
            "line_comment" | "block_comment" => {}
            _ => break,
        }
        prev = n.prev_sibling();
    }
    out
}

fn read_attribute(a: Node<'_>, src: &[u8], out: &mut Attrs) {
    let Some(path) = a.named_child(0) else {
        return;
    };
    let last = match path.kind() {
        "identifier" => path,
        "scoped_identifier" => match path.child_by_field_name("name") {
            Some(n) => n,
            None => return,
        },
        _ => return,
    };
    if &src[last.byte_range()] == b"test" {
        out.test = true;
    }
    if path.kind() == "identifier"
        && &src[path.byte_range()] == b"cfg"
        && let Some(args) = a.child_by_field_name("arguments")
    {
        out.cfg = out.cfg.max(test_cfg(args, src));
    }
}

fn is_outer_doc(n: Node<'_>) -> bool {
    matches!(n.kind(), "line_comment" | "block_comment") && n.child_by_field_name("outer").is_some()
}

fn doc_span(def: Node<'_>, src: &[u8]) -> Option<Span> {
    let mut first: Option<Node<'_>> = None;
    let mut last: Option<Node<'_>> = None;
    let mut prev = def.prev_sibling();
    while let Some(n) = prev {
        if is_outer_doc(n) {
            first = Some(n);
            last.get_or_insert(n);
        } else if !matches!(
            n.kind(),
            "attribute_item" | "line_comment" | "block_comment"
        ) {
            break;
        }
        prev = n.prev_sibling();
    }
    let (first, last) = (first?, last?);
    Some(crate::extract::span(
        src,
        first.start_byte(),
        last.end_byte(),
        first.start_position().row,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> tree_sitter::Tree {
        let mut p = tree_sitter::Parser::new();
        p.set_language(&(SPEC.language)()).unwrap();
        p.parse(src, None).unwrap()
    }

    #[test]
    fn cfg_test_forms() {
        use TestCfg::{Either, Excluded, Required};
        for (a, want) in [
            ("(test)", Required),
            ("( test )", Required),
            ("(all(test, feature = \"x\"))", Required),
            ("(all(unix, not(test)))", Excluded),
            ("(not(/* guard */ test),)", Excluded),
            ("(not(test))", Excluded),
            ("(any(test, unix))", Either),
            ("(feature = \"test\")", Either),
            ("(all(feature = \"x,not(test),y\", unix))", Either),
        ] {
            let src = format!("#![cfg{a}]");
            let tree = parse(&src);
            let mut file = FileState::default();
            let cfg = inner_cfg(tree.root_node(), src.as_bytes(), &mut file);
            assert_eq!(cfg, want, "{a}");
        }
    }

    #[test]
    fn impl_scope_names() {
        for (src, display, link) in [
            ("impl Foo {}", "Foo", Some("Foo")),
            ("impl<T> Foo<T> {}", "Foo", Some("Foo")),
            ("impl Tr for Foo {}", "<Foo as Tr>", Some("Foo")),
            (
                "impl<T> From<T> for a::Foo {}",
                "<a::Foo as From<T>>",
                Some("a::Foo"),
            ),
            ("impl Tr for &Foo {}", "<&Foo as Tr>", None),
        ] {
            let tree = parse(src);
            let imp = tree.root_node().named_child(0).unwrap();
            let ty = imp.child_by_field_name("type").unwrap();
            let n = scope_name(imp, ty, src.as_bytes());
            assert_eq!(n.display, display, "{src}");
            assert_eq!(n.link.as_deref(), link, "{src}");
        }
    }
}
