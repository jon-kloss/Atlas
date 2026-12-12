//! TypeScript and TSX: JavaScript's rules (see `javascript.rs`) plus
//! interfaces, enums, type aliases, abstract classes, namespaces and
//! `declare` forms (`.d.ts` files are ordinary TypeScript).

use atlas_core::Lang;

use super::javascript::{decorate, scan_file, skip};
use super::{LangSpec, plain_scope_name};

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
};

/// TSX is a superset of TypeScript: same query, compiled against its own grammar.
pub static TSX: LangSpec = LangSpec {
    lang: Lang::Tsx,
    language: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    ..TYPESCRIPT
};
