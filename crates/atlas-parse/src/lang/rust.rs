//! Rust: the first language with full support.
//!
//! - `exported` is a plain `pub` (not `pub(crate)` or other restricted forms).
//! - `test` is an attribute whose path ends in `test` on the item
//!   (`#[test]`, `#[tokio::test]`), `#[cfg(test)]` on the item, or
//!   `#[cfg(test)]` on any enclosing item (such as `mod tests`).
//! - The file's test marker is a test function outside any `#[cfg(test)]`
//!   item: inline test modules mark their symbols, not the file.
//! - The doc comment is the run of outer doc comments (`///`, `/** */`)
//!   before the item, attributes and plain comments between them allowed.
//!   tree-sitter places attributes and comments before an item as its
//!   siblings, so they are outside the definition span.
//! - `macro_rules!` definitions and anything inside a macro invocation are
//!   not symbols (SDD 21: parsed as written).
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
//! - Macro invocations: nothing inside them is read, and the macro name is
//!   not a reference; they are only counted.

use atlas_core::{Import, ImportForm, ImportedName, Lang, RefKind};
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
    scan_file: |_, _, _| {},
    refs_query: Some(include_str!("../../queries/rust/refs.scm")),
    imports,
    refine,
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

/// Every generic parameter list in the file that holds `n`, by one walk.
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
    let under_cfg_test = enclosing_items(def).any(|a| attrs(a, src).cfg_test)
        || std::iter::successors(def.parent(), |p| p.parent())
            .any(|p| inner_cfg_test_memo(p, src, file));
    sym.test = own.test || own.cfg_test || under_cfg_test;
    if own.test && !own.cfg_test && !under_cfg_test && is_function(def) {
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

/// [`inner_cfg_test`], answered once per container: it reads every child of
/// the container, so asking it for each member of a file or module with many
/// items was quadratic (issue #162).
fn inner_cfg_test_memo(n: Node<'_>, src: &[u8], file: &mut FileState) -> bool {
    if !matches!(n.kind(), "source_file" | "declaration_list") {
        return false;
    }
    *file
        .container_memo
        .entry(n.id())
        .or_insert_with(|| inner_cfg_test(n, src))
}

/// `#![cfg(test)]` at the top of the file or of a module body (`n` is the
/// `source_file` or a `declaration_list`).
fn inner_cfg_test(n: Node<'_>, src: &[u8]) -> bool {
    if !matches!(n.kind(), "source_file" | "declaration_list") {
        return false;
    }
    let mut c = n.walk();
    n.named_children(&mut c)
        .filter(|i| i.kind() == "inner_attribute_item")
        .filter_map(|i| i.named_child(0).filter(|a| a.kind() == "attribute"))
        .any(|a| {
            let mut out = Attrs::default();
            read_attribute(a, src, &mut out);
            out.cfg_test
        })
}

/// The arguments of `cfg(...)` require `test`: `(test)` or `(all(..., test, ...))`.
fn cfg_requires_test(args: &str) -> bool {
    let a: String = args.chars().filter(|c| !c.is_whitespace()).collect();
    if a == "(test)" {
        return true;
    }
    let Some(inner) = a.strip_prefix("(all(").and_then(|r| r.strip_suffix("))")) else {
        return false;
    };
    let mut depth = 0i32;
    let mut part = String::new();
    let mut parts = Vec::new();
    for ch in inner.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut part));
                continue;
            }
            _ => {}
        }
        part.push(ch);
    }
    parts.push(part);
    parts.iter().any(|p| p == "test")
}

#[derive(Default)]
struct Attrs {
    /// An attribute whose path ends in `test`.
    test: bool,
    /// `#[cfg(test)]`.
    cfg_test: bool,
}

/// The outer attributes written before `item`.
fn attrs(item: Node<'_>, src: &[u8]) -> Attrs {
    let mut out = Attrs::default();
    let mut prev = item.prev_sibling();
    while let Some(n) = prev {
        match n.kind() {
            "attribute_item" => {
                if let Some(a) = n.named_child(0).filter(|a| a.kind() == "attribute") {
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
    if path.kind() == "identifier" && &src[path.byte_range()] == b"cfg" {
        let args = a
            .child_by_field_name("arguments")
            .map(|t| text_one_line(t, src));
        if args.is_some_and(|t| cfg_requires_test(&t)) {
            out.cfg_test = true;
        }
    }
}

/// The items (not blocks or lists) that enclose `n`.
fn enclosing_items(n: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    std::iter::successors(n.parent(), |p| p.parent()).filter(|p| p.kind().ends_with("_item"))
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
        for (a, want) in [
            ("(test)", true),
            ("( test )", true),
            ("(all(test, feature = \"x\"))", true),
            ("(all(unix, not(test)))", false),
            ("(not(test))", false),
            ("(any(test, unix))", false),
            ("(feature = \"test\")", false),
        ] {
            assert_eq!(cfg_requires_test(a), want, "{a}");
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
