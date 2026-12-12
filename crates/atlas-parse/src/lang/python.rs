//! Python at M0 depth: functions, classes and methods; `exported` for a
//! name without a leading underscore (dunder names such as `__init__` count) that is not nested in a function; no
//! tests or doc comments yet (story #73).

use atlas_core::Lang;
use tree_sitter::Node;

use super::{FileState, LangSpec, plain_scope_name};
use crate::Symbol;

pub static SPEC: LangSpec = LangSpec {
    lang: Lang::Python,
    language: || tree_sitter_python::LANGUAGE.into(),
    symbols_query: include_str!("../../queries/python/symbols.scm"),
    separator: ".",
    scope_name: plain_scope_name,
    decorate,
    skip: |_, _, _| false,
    scan_file: |_, _, _| {},
};

fn decorate(def: Node<'_>, _src: &[u8], sym: &mut Symbol, _file: &mut FileState) {
    let in_function = std::iter::successors(def.parent(), |p| p.parent())
        .any(|p| p.kind() == "function_definition");
    let dunder = sym.name.len() > 4 && sym.name.starts_with("__") && sym.name.ends_with("__");
    sym.exported = (dunder || !sym.name.starts_with('_')) && !in_function;
}
