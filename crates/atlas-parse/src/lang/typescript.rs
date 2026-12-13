//! TypeScript and TSX: JavaScript's rules (see `javascript.rs`) plus
//! interfaces, enums, type aliases, abstract classes, namespaces and
//! `declare` forms (`.d.ts` files are ordinary TypeScript).
//!
//! References add to JavaScript's (`queries/typescript/refs.scm`, and
//! `tsx.scm` for JSX in TSX):
//! - Type uses: every type name in annotations, generic arguments, `as` and
//!   `satisfies`, and `typeof X` in a type; `a.B` has qualifier `a`. Not
//!   definition names, a type parameter of an enclosing declaration, a name
//!   of the standard library's global types (`Array`, `Promise`, `Record`,
//!   utility types, ...; only when unqualified), or a name an inherit record
//!   covers. Keyword types (`string`) are other nodes and never match.
//! - Inherit: `class A extends B`, `class A implements I, J.K<T>` and
//!   `interface A extends B`, with the base's path as qualifier and generic
//!   arguments dropped. `extends` of a call (`extends mixin(B)`) is not read.

use atlas_core::{Lang, RefKind};
use tree_sitter::Node;

use super::javascript::{decorate, imports, refine as refine_js, scan_file, skip};
use super::rust::generics;
use super::{LangSpec, RefMatch, RefState, plain_scope_name, qualifier_text};

const QUERY: &str = include_str!("../../queries/typescript/symbols.scm");

pub static TYPESCRIPT: LangSpec = LangSpec {
    lang: Lang::TypeScript,
    language: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
    symbols_query: QUERY,
    separator: ".",
    scope_name: plain_scope_name,
    decorate,
    skip,
    scan_file,
    refs_query: Some(include_str!("../../queries/typescript/refs.scm")),
    imports,
    refine,
    macro_refs: None,
};

/// TSX is a superset of TypeScript: same query, compiled against its own grammar.
pub static TSX: LangSpec = LangSpec {
    lang: Lang::Tsx,
    language: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    refs_query: Some(concat!(
        include_str!("../../queries/typescript/refs.scm"),
        "\n",
        include_str!("../../queries/typescript/tsx.scm")
    )),
    ..TYPESCRIPT
};

/// Global types of the language and its standard library that no repository
/// defines (unqualified uses only).
const BUILTIN_TYPES: &[&str] = &[
    "Array",
    "ArrayBuffer",
    "ArrayLike",
    "AsyncGenerator",
    "AsyncIterable",
    "AsyncIterableIterator",
    "AsyncIterator",
    "Awaited",
    "BigInt",
    "Boolean",
    "Capitalize",
    "ConstructorParameters",
    "DataView",
    "Date",
    "Error",
    "Exclude",
    "Extract",
    "Function",
    "Generator",
    "InstanceType",
    "Iterable",
    "IterableIterator",
    "Iterator",
    "Lowercase",
    "Map",
    "NonNullable",
    "Number",
    "Object",
    "Omit",
    "Parameters",
    "Partial",
    "Pick",
    "Promise",
    "PromiseLike",
    "Readonly",
    "ReadonlyArray",
    "ReadonlyMap",
    "ReadonlySet",
    "Record",
    "RegExp",
    "Required",
    "ReturnType",
    "Set",
    "String",
    "Symbol",
    "ThisParameterType",
    "ThisType",
    "Uncapitalize",
    "Uppercase",
    "WeakMap",
    "WeakSet",
];

/// Parents whose `name` field is the definition of a type.
const TYPE_DEFINITIONS: &[&str] = &[
    "class_declaration",
    "abstract_class_declaration",
    "class",
    "interface_declaration",
    "type_alias_declaration",
    "type_parameter",
    "mapped_type_clause",
];

fn refine(m: &RefMatch<'_>, src: &[u8], state: &mut RefState) -> Option<String> {
    if m.kind != RefKind::TypeUse {
        return refine_js(m, src, state);
    }
    let n = m.node;
    if n.kind() == "type_identifier" && !keep_bare_type(n, src, state) {
        return None;
    }
    if n.kind() == "nested_type_identifier" && in_heritage(n) {
        return None;
    }
    Some(
        m.qualifier
            .map_or_else(String::new, |q| qualifier_text(q, src)),
    )
}

/// Whether a bare `type_identifier` is a type use.
fn keep_bare_type(n: Node<'_>, src: &[u8], state: &mut RefState) -> bool {
    let name = &src[n.byte_range()];
    let Ok(name) = std::str::from_utf8(name) else {
        return true;
    };
    if let Some(p) = n.parent() {
        let is_name = p.child_by_field_name("name") == Some(n);
        match p.kind() {
            // The `a.B` has its own match.
            "nested_type_identifier" if is_name => return false,
            "infer_type" => return false,
            k if is_name && TYPE_DEFINITIONS.contains(&k) => return false,
            _ => {}
        }
        if in_heritage(n) {
            return false;
        }
        // A bare name only: `Array<T>` is a generic type with the name
        // in its `name` field, so the check is on the name itself.
        if BUILTIN_TYPES.contains(&name) {
            return false;
        }
    }
    // `Node::parent` searches down from the root, so the generic parameters
    // of the file are gathered once, and only a name some item declares is
    // checked against the items that hold this node.
    let g = state.generics.get_or_insert_with(|| generics(n, src));
    if !g.names.contains(name) {
        return true;
    }
    let at = n.start_byte();
    !g.owners
        .iter()
        .any(|(s, e, names)| (*s..*e).contains(&at) && names.iter().any(|x| x == name))
}

/// A type in the `implements` or interface `extends` list: the inherit
/// record covers it.
fn in_heritage(n: Node<'_>) -> bool {
    let mut m = n;
    if let Some(p) = m.parent()
        && p.kind() == "generic_type"
        && p.child_by_field_name("name") == Some(m)
    {
        m = p;
    }
    m.parent()
        .is_some_and(|p| matches!(p.kind(), "implements_clause" | "extends_type_clause"))
}
