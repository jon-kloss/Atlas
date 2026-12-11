//! JavaScript at M0 depth: coarse kinds, `exported` when the definition
//! sits in an `export` statement, no tests or doc comments yet (story #72).

use atlas_core::Lang;
use tree_sitter::Node;

use super::{FileState, LangSpec, plain_scope_name};
use crate::Symbol;

pub static SPEC: LangSpec = LangSpec {
    lang: Lang::JavaScript,
    language: || tree_sitter_javascript::LANGUAGE.into(),
    symbols_query: include_str!("../../queries/javascript/symbols.scm"),
    separator: ".",
    scope_name: plain_scope_name,
    decorate,
};

/// Shared with TypeScript. A `const f = () => ...` declarator is exported
/// when its declaration is.
pub(super) fn decorate(def: Node<'_>, _src: &[u8], sym: &mut Symbol, _file: &mut FileState) {
    let mut up = def.parent();
    if def.kind() == "variable_declarator" {
        up = up.and_then(|p| p.parent());
    }
    sym.exported = up.is_some_and(|p| p.kind() == "export_statement");
}
