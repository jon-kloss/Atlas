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

use atlas_core::Lang;
use tree_sitter::Node;

use super::{FileState, LangSpec, ScopeName, text_one_line};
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
};

/// `impl Foo` is `Foo`, `impl<T> Foo<T>` is `Foo`, `impl Trait for Foo` is
/// `<Foo as Trait>`; the members' parent is `Foo` when the file defines it.
/// An inline module is its name.
fn scope_name(scope: Node<'_>, name: Node<'_>, src: &[u8]) -> ScopeName {
    if scope.kind() != "impl_item" {
        return super::plain_scope_name(scope, name, src);
    }
    let base = match name.kind() {
        "type_identifier" | "scoped_type_identifier" => Some(text_one_line(name, src)),
        "generic_type" => name
            .child_by_field_name("type")
            .map(|t| text_one_line(t, src)),
        _ => None,
    };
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
