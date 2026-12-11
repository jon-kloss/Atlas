//! TypeScript and TSX at M0 depth: coarse kinds, `exported` when the
//! definition sits in an `export` statement, no tests or doc comments yet
//! (story #72).

use atlas_core::Lang;

use super::{LangSpec, plain_scope_name};

const QUERY: &str = include_str!("../../queries/typescript/symbols.scm");

pub static TYPESCRIPT: LangSpec = LangSpec {
    lang: Lang::TypeScript,
    language: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
    symbols_query: QUERY,
    separator: ".",
    scope_name: plain_scope_name,
    decorate: super::javascript::decorate,
};

/// TSX is a superset of TypeScript: same query, compiled against its own grammar.
pub static TSX: LangSpec = LangSpec {
    lang: Lang::Tsx,
    language: || tree_sitter_typescript::LANGUAGE_TSX.into(),
    ..TYPESCRIPT
};
