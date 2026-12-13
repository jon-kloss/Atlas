//! JavaScript, and the code TypeScript shares with it (`typescript.rs`).
//!
//! - A symbol is a function, class, interface, enum or type alias declaration
//!   wherever it stands (a named function inside a function body counts), a
//!   method of a class or interface, and at module level (the program, or the
//!   body of a `namespace` or `declare module`) every `const` (a constant, or
//!   a function or class when that is its value) and any variable whose value
//!   is a function or a class. Callbacks, object-literal methods and
//!   IIFEs are not symbols.
//! - `exported`: the definition sits under an `export` statement, or the
//!   file exports its name elsewhere (`export { a as b }`, `export default a`,
//!   `module.exports = a`, `module.exports = { a, b: c }`, `exports.n = a`).
//!   Members of a class or interface are never exported by themselves.
//! - `test` is never set (tests here are calls, not declarations). The
//!   file's test marker is an import or `require` of a test framework.
//! - `doc` is the JSDoc comment (`/** */`) directly before the definition.
//! - Overload signatures are dropped when an implementation of the same name
//!   follows them; interface method signatures are all kept, with ordinals.

use atlas_core::{Lang, SymbolKind};
use tree_sitter::Node;

use super::{FileState, LangSpec, no_imports, plain_refine, plain_scope_name, text};
use crate::{Span, Symbol};

pub static SPEC: LangSpec = LangSpec {
    lang: Lang::JavaScript,
    language: || tree_sitter_javascript::LANGUAGE.into(),
    symbols_query: include_str!("../../queries/javascript/symbols.scm"),
    separator: ".",
    scope_name: plain_scope_name,
    decorate,
    skip,
    scan_file,
    // References: issue #299.
    refs_query: None,
    imports: no_imports,
    refine: plain_refine,
};

/// Modules whose import marks a file as a test (SDD 4.1 kind rule 3).
const TEST_MODULES: &[&str] = &[
    "vitest",
    "jest",
    "@jest/globals",
    "mocha",
    "node:test",
    "@playwright/test",
    "cypress",
    "ava",
    "tap",
    "bun:test",
];

/// Value kinds that make a declarator a function or a class, not a constant.
fn is_function_or_class(kind: &str) -> bool {
    matches!(
        kind,
        "arrow_function" | "function_expression" | "function" | "generator_function" | "class"
    )
}

/// The node that holds the declaration: the program, or the body of a module
/// block. `None` for anything nested deeper. Looks through `export` and
/// `declare` wrappers.
fn module_container(decl: Node<'_>) -> Option<Node<'_>> {
    let mut up = decl.parent()?;
    if matches!(up.kind(), "export_statement" | "ambient_declaration") {
        up = up.parent()?;
        // `export declare ...`
        if up.kind() == "export_statement" {
            up = up.parent()?;
        }
    }
    match up.kind() {
        "program" => Some(up),
        "statement_block"
            if up
                .parent()
                .is_some_and(|p| matches!(p.kind(), "internal_module" | "module")) =>
        {
            Some(up)
        }
        _ => None,
    }
}

fn declarator_at_module_level(d: Node<'_>) -> bool {
    d.parent()
        .filter(|p| matches!(p.kind(), "lexical_declaration" | "variable_declaration"))
        .is_some_and(|decl| module_container(decl).is_some())
}

fn is_const(d: Node<'_>) -> bool {
    d.parent()
        .and_then(|p| p.child(0))
        .is_some_and(|c| c.kind() == "const")
}

pub(super) fn skip(def: Node<'_>, kind: SymbolKind, src: &[u8]) -> bool {
    match def.kind() {
        "variable_declarator" => {
            if !declarator_at_module_level(def) {
                return true;
            }
            if kind == SymbolKind::Constant {
                let function = def
                    .child_by_field_name("value")
                    .is_some_and(|v| is_function_or_class(v.kind()));
                return function || !is_const(def);
            }
            false
        }
        _ if def.parent().is_some_and(|p| p.kind() == "class_body") && !class_is_symbol(def) => {
            true
        }
        "function_signature" | "method_signature" => {
            // An overload signature: dropped when the implementation follows.
            let in_class = def.parent().is_some_and(|p| p.kind() == "class_body");
            (def.kind() == "function_signature" || in_class) && implementation_follows(def, src)
        }
        _ => false,
    }
}

/// Whether the class around a member is itself a symbol: a declaration, or
/// a class expression bound at module level or exported by default. Members
/// of other class expressions (`x.Y = class {}`, one passed as an argument)
/// are not symbols.
fn class_is_symbol(member: Node<'_>) -> bool {
    let Some(class) = member.parent().and_then(|b| b.parent()) else {
        return false;
    };
    if class.kind() != "class" {
        return true;
    }
    match class.parent() {
        Some(p) if p.kind() == "export_statement" => true,
        Some(p) if p.kind() == "variable_declarator" => declarator_at_module_level(p),
        _ => false,
    }
}

fn name_text(n: Node<'_>, src: &[u8]) -> Option<String> {
    n.child_by_field_name("name").map(|n| text(n, src))
}

/// Whether a signature is followed, in the same scope, by the implementation
/// with the same name (other overload signatures and comments in between).
fn implementation_follows(sig: Node<'_>, src: &[u8]) -> bool {
    let Some(name) = name_text(sig, src) else {
        return false;
    };
    let is_method = sig.kind() == "method_signature";
    let wrapped = sig
        .parent()
        .is_some_and(|p| matches!(p.kind(), "export_statement" | "ambient_declaration"));
    let mut cur = if wrapped { sig.parent() } else { Some(sig) };
    while let Some(n) = cur.and_then(|c| c.next_named_sibling()) {
        cur = Some(n);
        if n.kind() == "comment" {
            continue;
        }
        let inner = if matches!(n.kind(), "export_statement" | "ambient_declaration") {
            match n
                .child_by_field_name("declaration")
                .or_else(|| n.named_child(0))
            {
                Some(i) if i.kind() == "ambient_declaration" => i.named_child(0),
                other => other,
            }
        } else {
            Some(n)
        };
        let Some(inner) = inner else { return false };
        let same = name_text(inner, src).is_some_and(|x| x == name);
        match inner.kind() {
            "function_declaration" if !is_method => return same,
            "method_definition" if is_method => return same,
            "function_signature" if !is_method && same => {}
            "method_signature" if is_method && same => {}
            _ => return false,
        }
    }
    false
}

/// Once per file: the test marker, and the names the file exports away from
/// their definitions. Only the top level is read.
pub(super) fn scan_file(root: Node<'_>, src: &[u8], file: &mut FileState) {
    let mut c = root.walk();
    for n in root.named_children(&mut c) {
        match n.kind() {
            "import_statement" => {
                let type_only = (0..n.child_count()).any(|i| {
                    n.child(i)
                        .is_some_and(|c| !c.is_named() && c.kind() == "type")
                });
                if type_only {
                    continue;
                }
                if let Some(s) = n.child_by_field_name("source") {
                    note_module(s, src, file);
                }
                // `import x = require('m')`
                let mut ic = n.walk();
                for ch in n.named_children(&mut ic) {
                    note_require(ch, src, file);
                }
            }
            // `const x = require('m')`
            "lexical_declaration" | "variable_declaration" => {
                let mut dc = n.walk();
                for d in n.named_children(&mut dc) {
                    if let Some(v) = d.child_by_field_name("value") {
                        note_require(v, src, file);
                    }
                }
            }
            "expression_statement" => {
                let Some(e) = n.named_child(0) else { continue };
                if e.kind() == "call_expression" {
                    note_require(e, src, file);
                } else if e.kind() == "assignment_expression" {
                    note_assignment(e, src, file);
                }
            }
            "export_statement" => note_export(n, src, file),
            _ => {}
        }
    }
}

/// The text of a string literal without its quotes.
fn string_value(s: Node<'_>, src: &[u8]) -> Option<String> {
    if s.kind() != "string" {
        return None;
    }
    let t = text(s, src);
    Some(t.trim_matches(['"', '\'']).to_owned())
}

fn note_module(s: Node<'_>, src: &[u8], file: &mut FileState) {
    if let Some(m) = string_value(s, src)
        && TEST_MODULES.contains(&m.as_str())
    {
        file.has_test_marker = true;
    }
}

/// Recognises `require('m')` as a plain call and the `require` clause of
/// `import x = require('m')`. Not recognised: `await import('m')` and
/// `require('m').member`.
fn note_require(v: Node<'_>, src: &[u8], file: &mut FileState) {
    let call = match v.kind() {
        "call_expression" => v,
        "import_require_clause" => {
            if let Some(s) = v.child_by_field_name("source") {
                note_module(s, src, file);
            }
            return;
        }
        _ => return,
    };
    let is_require = call
        .child_by_field_name("function")
        .is_some_and(|f| f.kind() == "identifier" && text(f, src) == "require");
    if !is_require {
        return;
    }
    if let Some(a) = call
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(0))
    {
        note_module(a, src, file);
    }
}

fn note_export(n: Node<'_>, src: &[u8], file: &mut FileState) {
    // `export { a, b as c }` of this file's own names; `export { a } from 'm'`
    // re-exports and defines nothing here.
    if n.child_by_field_name("source").is_none() {
        let mut c = n.walk();
        for ch in n.named_children(&mut c) {
            if ch.kind() == "export_clause" {
                let mut cc = ch.walk();
                for spec in ch.named_children(&mut cc) {
                    if let Some(name) = spec.child_by_field_name("name") {
                        file.exported_names.insert(text(name, src));
                    }
                }
            }
        }
    }
    // `export default name;`
    if let Some(v) = n.child_by_field_name("value")
        && v.kind() == "identifier"
    {
        file.exported_names.insert(text(v, src));
    }
}

fn is_ident(n: Node<'_>, src: &[u8], name: &str) -> bool {
    n.kind() == "identifier" && text(n, src) == name
}

/// `module.exports = ...` and `exports.n = ...` / `module.exports.n = ...`.
fn note_assignment(e: Node<'_>, src: &[u8], file: &mut FileState) {
    let (Some(left), Some(right)) = (
        e.child_by_field_name("left"),
        e.child_by_field_name("right"),
    ) else {
        return;
    };
    if left.kind() != "member_expression" {
        return;
    }
    let (Some(obj), Some(prop)) = (
        left.child_by_field_name("object"),
        left.child_by_field_name("property"),
    ) else {
        return;
    };
    let whole = is_ident(obj, src, "module") && text(prop, src) == "exports";
    let member = is_ident(obj, src, "exports")
        || (obj.kind() == "member_expression"
            && obj
                .child_by_field_name("object")
                .is_some_and(|o| is_ident(o, src, "module"))
            && obj
                .child_by_field_name("property")
                .is_some_and(|p| text(p, src) == "exports"));
    if !whole && !member {
        return;
    }
    match right.kind() {
        "identifier" => {
            file.exported_names.insert(text(right, src));
        }
        "object" if whole => {
            let mut c = right.walk();
            for ch in right.named_children(&mut c) {
                match ch.kind() {
                    "shorthand_property_identifier" => {
                        file.exported_names.insert(text(ch, src));
                    }
                    "pair" => {
                        if let Some(v) = ch
                            .child_by_field_name("value")
                            .filter(|v| v.kind() == "identifier")
                        {
                            file.exported_names.insert(text(v, src));
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// The node that carries the definition's `export` and doc comment: the
/// definition itself, or the declaration statement and `export` around it.
fn outermost(def: Node<'_>) -> Node<'_> {
    let mut n = def;
    if n.kind() == "variable_declarator" {
        match n.parent() {
            Some(p) => n = p,
            None => return n,
        }
    }
    while let Some(p) = n.parent() {
        if matches!(p.kind(), "export_statement" | "ambient_declaration") {
            n = p;
        } else {
            break;
        }
    }
    n
}

/// Shared with TypeScript.
pub(super) fn decorate(def: Node<'_>, src: &[u8], sym: &mut Symbol, file: &mut FileState) {
    let outer = outermost(def);
    let under_export = outer.kind() == "export_statement";
    let top_level = outer.parent().is_some_and(|p| p.kind() == "program");
    let is_member = matches!(sym.kind, SymbolKind::Method);
    sym.exported =
        under_export || (top_level && !is_member && file.exported_names.contains(&sym.name));
    sym.doc = doc_span(def, outer, src);
}

/// The JSDoc comment directly before the definition (only whitespace and
/// other comments between are not allowed).
fn doc_span(def: Node<'_>, outer: Node<'_>, src: &[u8]) -> Option<Span> {
    // Of several declarators in one declaration, only the first has the doc.
    if def.kind() == "variable_declarator"
        && def
            .prev_named_sibling()
            .is_some_and(|p| p.kind() == "variable_declarator")
    {
        return None;
    }
    // Overload signatures before the implementation: the doc sits on the first.
    let mut first = outer;
    if matches!(def.kind(), "function_declaration" | "method_definition") {
        while let Some(p) = first.prev_sibling() {
            let inner = if matches!(p.kind(), "export_statement" | "ambient_declaration") {
                p.child_by_field_name("declaration")
                    .or_else(|| p.named_child(0))
            } else {
                Some(p)
            };
            if inner.is_some_and(|i| matches!(i.kind(), "function_signature" | "method_signature"))
            {
                first = p;
            } else {
                break;
            }
        }
    }
    let c = first.prev_sibling()?;
    if c.kind() != "comment"
        || c.byte_range().len() < 5
        || !src[c.byte_range()].starts_with(b"/**")
        || c.end_position().row + 1 < first.start_position().row
    {
        return None;
    }
    Some(crate::extract::span(
        src,
        c.start_byte(),
        c.end_byte(),
        c.start_position().row,
    ))
}
