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
//!
//! References (`queries/javascript/refs.scm`, `queries/typescript/refs.scm`).
//! Imports, one record per kind of binding in a statement, `module` exactly
//! as written without its quotes (a template literal with no substitution
//! counts), `names` as `name` imported from the module and `alias` the local
//! binding (for `export ... from`, the name it is exported as):
//! - `import d from 'm'` is `Default` with `default` as `d`; `import * as ns`
//!   is `Namespace` with `*` as `ns`; `import {a, b as c}` is `Named`;
//!   `import 'm'` is `SideEffect`. `import d, {a}` gives two records, in that
//!   order. TypeScript `import type` is the same as `import`.
//! - `export {a as b} from 'm'` is `ReExport` with `a` as `b`;
//!   `export {a as b}` with no source, where `a` is bound by an `import` of
//!   the same module body, is `ReExport` from that import's module, with
//!   the name as imported there (`default`, `*`, or its own) as `b`;
//!   `export * from 'm'` is `ReExport` with no names; `export * as q from 'm'`
//!   has `*` as `q`.
//! - `require('m')` is `Require`: with `*` as `x` when it is the value of a
//!   `const`, `let` or `var` declarator `x`; with the destructured names
//!   (`{a, b: c}`; nested patterns and rest are left out); with `foo` as `x`
//!   for `const x = require('m').foo`; otherwise with no names. TypeScript's
//!   `import x = require('m')` is `Require` with `*` as `x`.
//! - `import('m')` is `Named` with no names. A `require` or `import()` whose
//!   argument is not a literal records nothing. `export =` is not an import.
//! - A call has the last property as its name and the object as written as
//!   qualifier, with `?.` and `!.` written `.` (`a?.b.c()` has qualifier
//!   `a.b` and name `c`); `this` and `super` stay. `new X()` is a call to `X`; a bare
//!   `require(...)` call is dropped. A JSX element whose name (or, for
//!   `<Ns.Item>`, whose object) starts with an upper-case letter is a call.
//! - `class A extends B` is an inherit of `B` from the scope `A`.

use atlas_core::{Import, ImportForm, ImportedName, Lang, RefKind, SymbolKind};
use tree_sitter::Node;

use super::{
    FileState, LangSpec, RawImport, RefMatch, RefState, plain_scope_name, qualifier_text, text,
};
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
    refs_query: Some(include_str!("../../queries/javascript/refs.scm")),
    imports,
    refine,
    macro_refs: None,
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

// References.

/// The value of a string literal specifier as written, or a template literal
/// without substitutions; `None` for anything else.
fn specifier(n: Node<'_>, src: &[u8]) -> Option<String> {
    match n.kind() {
        "string" => {}
        "template_string" => {
            let mut c = n.walk();
            if n.named_children(&mut c)
                .any(|k| k.kind() == "template_substitution")
            {
                return None;
            }
        }
        _ => return None,
    }
    let raw = &src[n.byte_range()];
    // The quotes are one byte each; a string cut short by a syntax error may
    // have lost the closing one.
    let inner = raw.get(1..)?;
    let inner = match inner.last() {
        Some(q) if Some(q) == raw.first() => &inner[..inner.len() - 1],
        _ => inner,
    };
    Some(String::from_utf8_lossy(inner).into_owned())
}

fn line_of(n: Node<'_>) -> u32 {
    u32::try_from(n.start_position().row + 1).unwrap_or(u32::MAX)
}

fn push(
    out: &mut Vec<RawImport>,
    at: Node<'_>,
    module: &str,
    form: ImportForm,
    names: Vec<ImportedName>,
) {
    out.push(RawImport {
        at: at.start_byte(),
        import: Import {
            module: module.to_owned(),
            form,
            level: 0,
            names,
            scope: None,
            line: line_of(at),
        },
    });
}

fn star(alias: Node<'_>, src: &[u8]) -> ImportedName {
    ImportedName {
        name: "*".to_owned(),
        alias: Some(text(alias, src)),
    }
}

/// The name of an import or export specifier: an identifier or a string.
fn specifier_name(n: Node<'_>, src: &[u8]) -> String {
    specifier(n, src).unwrap_or_else(|| text(n, src))
}

/// The names of `{a, b as c}` (`import` and `export` clauses).
fn clause_names(clause: Node<'_>, src: &[u8]) -> Vec<ImportedName> {
    let mut c = clause.walk();
    clause
        .named_children(&mut c)
        .filter_map(|s| {
            let name = specifier_name(s.child_by_field_name("name")?, src);
            let alias = s
                .child_by_field_name("alias")
                .map(|a| specifier_name(a, src));
            Some(ImportedName { name, alias })
        })
        .collect()
}

/// See the module documentation for what each import node gives.
pub(super) fn imports(node: Node<'_>, src: &[u8], out: &mut Vec<RawImport>) {
    match node.kind() {
        "import_statement" => {
            let Some(module) = node
                .child_by_field_name("source")
                .and_then(|s| specifier(s, src))
            else {
                // `import x = require('m')` keeps its source in the clause.
                let mut c = node.walk();
                for clause in node.named_children(&mut c) {
                    if clause.kind() == "import_require_clause"
                        && let (Some(id), Some(m)) = (
                            clause.named_child(0),
                            clause
                                .child_by_field_name("source")
                                .and_then(|s| specifier(s, src)),
                        )
                    {
                        push(out, node, &m, ImportForm::Require, vec![star(id, src)]);
                    }
                }
                return;
            };
            let mut c = node.walk();
            let clause = node
                .named_children(&mut c)
                .find(|n| n.kind() == "import_clause");
            let Some(clause) = clause else {
                push(out, node, &module, ImportForm::SideEffect, Vec::new());
                return;
            };
            let mut cc = clause.walk();
            for part in clause.named_children(&mut cc) {
                match part.kind() {
                    "identifier" => {
                        let names = vec![ImportedName {
                            name: "default".to_owned(),
                            alias: Some(text(part, src)),
                        }];
                        push(out, node, &module, ImportForm::Default, names);
                    }
                    "namespace_import" => {
                        if let Some(id) = part.named_child(0) {
                            push(
                                out,
                                node,
                                &module,
                                ImportForm::Namespace,
                                vec![star(id, src)],
                            );
                        }
                    }
                    "named_imports" => {
                        push(
                            out,
                            node,
                            &module,
                            ImportForm::Named,
                            clause_names(part, src),
                        );
                    }
                    _ => {}
                }
            }
        }
        "export_statement" => {
            let Some(module) = node
                .child_by_field_name("source")
                .and_then(|s| specifier(s, src))
            else {
                local_reexports(node, src, out);
                return;
            };
            let mut names = Vec::new();
            let mut c = node.walk();
            for part in node.named_children(&mut c) {
                match part.kind() {
                    "export_clause" => names = clause_names(part, src),
                    "namespace_export" => {
                        if let Some(id) = part.named_child(0) {
                            names = vec![star(id, src)];
                        }
                    }
                    _ => {}
                }
            }
            push(out, node, &module, ImportForm::ReExport, names);
        }
        "call_expression" => {
            let Some(module) = node
                .child_by_field_name("arguments")
                .and_then(|a| a.named_child(0))
                .and_then(|a| specifier(a, src))
            else {
                return;
            };
            let is_require = node
                .child_by_field_name("function")
                .is_some_and(|f| f.kind() == "identifier");
            if is_require {
                push(
                    out,
                    node,
                    &module,
                    ImportForm::Require,
                    require_names(node, src),
                );
            } else {
                push(out, node, &module, ImportForm::Named, Vec::new());
            }
        }
        _ => {}
    }
}

/// `export { a, b as c }` with no source, for the names an `import` of the
/// same module body binds: a `ReExport` record per imported module, with
/// the name as imported (`default`, `*` or the export's own name) and the
/// exported name as alias, in the order of the clause. Names the file
/// defines itself are left out.
fn local_reexports(node: Node<'_>, src: &[u8], out: &mut Vec<RawImport>) {
    let mut c = node.walk();
    let Some(clause) = node
        .named_children(&mut c)
        .find(|n| n.kind() == "export_clause")
    else {
        return;
    };
    let Some(body) = node.parent() else {
        return;
    };
    // Local name to (module, imported name), from the imports beside it.
    let mut bound: Vec<(String, String, String)> = Vec::new();
    let mut bc = body.walk();
    for st in body.named_children(&mut bc) {
        if st.kind() != "import_statement" {
            continue;
        }
        let mut raw = Vec::new();
        imports(st, src, &mut raw);
        for r in raw {
            if matches!(r.import.form, ImportForm::SideEffect | ImportForm::Require) {
                continue;
            }
            for n in r.import.names {
                let local = n.alias.clone().unwrap_or_else(|| n.name.clone());
                bound.push((local, r.import.module.clone(), n.name));
            }
        }
    }
    let mut by_module: Vec<(String, Vec<ImportedName>)> = Vec::new();
    for n in clause_names(clause, src) {
        let Some((_, module, imported)) = bound.iter().find(|(l, _, _)| *l == n.name) else {
            continue;
        };
        let exported = n.alias.clone().unwrap_or_else(|| n.name.clone());
        let name = ImportedName {
            name: imported.clone(),
            alias: Some(exported),
        };
        match by_module.iter_mut().find(|(m, _)| m == module) {
            Some((_, v)) => v.push(name),
            None => by_module.push((module.clone(), vec![name])),
        }
    }
    for (module, names) in by_module {
        push(out, node, &module, ImportForm::ReExport, names);
    }
}

/// The names a `require` call binds, from the declarator it is the value of.
fn require_names(call: Node<'_>, src: &[u8]) -> Vec<ImportedName> {
    let mut value = call;
    let mut member = None;
    if let Some(p) = call.parent()
        && p.kind() == "member_expression"
        && p.child_by_field_name("object") == Some(call)
    {
        member = p.child_by_field_name("property");
        value = p;
    }
    let Some(decl) = value.parent().filter(|d| {
        d.kind() == "variable_declarator" && d.child_by_field_name("value") == Some(value)
    }) else {
        return Vec::new();
    };
    let Some(target) = decl.child_by_field_name("name") else {
        return Vec::new();
    };
    match (member, target.kind()) {
        (None, "identifier") => vec![star(target, src)],
        (Some(prop), "identifier") => vec![ImportedName {
            name: text(prop, src),
            alias: Some(text(target, src)),
        }],
        (None, "object_pattern") => {
            let mut names = Vec::new();
            let mut c = target.walk();
            for p in target.named_children(&mut c) {
                match p.kind() {
                    "shorthand_property_identifier_pattern" => names.push(ImportedName {
                        name: text(p, src),
                        alias: None,
                    }),
                    "object_assignment_pattern" => {
                        if let Some(l) = p.child_by_field_name("left") {
                            names.push(ImportedName {
                                name: text(l, src),
                                alias: None,
                            });
                        }
                    }
                    "pair_pattern" => {
                        let (Some(key), Some(v)) =
                            (p.child_by_field_name("key"), p.child_by_field_name("value"))
                        else {
                            continue;
                        };
                        let v = if v.kind() == "assignment_pattern" {
                            v.child_by_field_name("left").unwrap_or(v)
                        } else {
                            v
                        };
                        if v.kind() == "identifier" {
                            let (name, alias) = (specifier_name(key, src), text(v, src));
                            names.push(ImportedName {
                                alias: (alias != name).then_some(alias),
                                name,
                            });
                        }
                    }
                    _ => {}
                }
            }
            names
        }
        _ => Vec::new(),
    }
}

/// Qualifier as written, with optional chaining and non-null assertions
/// written as plain member access.
fn qualifier(q: Node<'_>, src: &[u8]) -> String {
    let t = qualifier_text(q, src);
    // Not inside a string or template: `get("a!.b").run()` stays as written.
    if (t.contains("?.") || t.contains('!')) && !t.contains(['"', '\'', '`']) {
        t.replace("?.", ".")
            .replace("!.", ".")
            .trim_end_matches('!')
            .to_owned()
    } else {
        t
    }
}

fn starts_upper(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_uppercase)
}

/// JavaScript and TypeScript (`typescript.rs` adds type uses on top).
pub(super) fn refine(m: &RefMatch<'_>, src: &[u8], _state: &mut RefState) -> Option<String> {
    if m.kind != RefKind::Call {
        return Some(m.qualifier.map_or_else(String::new, |q| qualifier(q, src)));
    }
    let q = m.qualifier.map_or_else(String::new, |q| qualifier(q, src));
    if m.node.kind().starts_with("jsx_") {
        // A component: `<Item>`, `<ui.Item>`, `<Ns.item>`.
        let name = std::str::from_utf8(&src[m.name.byte_range()]).ok()?;
        return (starts_upper(name) || starts_upper(&q)).then_some(q);
    }
    // `require('m')` is an import, not a call to a function of the repository.
    if q.is_empty() && &src[m.name.byte_range()] == b"require" {
        return None;
    }
    Some(q)
}
