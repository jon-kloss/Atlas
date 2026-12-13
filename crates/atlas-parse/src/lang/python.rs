//! Python.
//!
//! - A symbol is a function (`def`, `async def`) or class wherever it stands,
//!   and at module level an assignment, annotated or not, to one upper-case
//!   name (`MAX_RETRIES`, `_CACHE: dict = {}`), which is a constant. Lower-case
//!   module variables are not symbols. A function whose nearest enclosing
//!   definition is a class is a method. Both branches of a conditional
//!   definition are symbols (ordinals 0 and 1).
//! - A decorated definition starts at its first decorator; its signature
//!   starts at `def`, `async def` or `class`.
//! - `exported`: at module level, the name is listed in a literal list or
//!   tuple assigned to `__all__` (`=` or `+=`); with no such literal, it does
//!   not start with an underscore. A member of a class (method or nested
//!   class): the name does not start with an underscore, or is a dunder
//!   name. Anything nested in a function is not exported.
//! - A single upper-case letter (`T = TypeVar("T")`) is a constant too.
//! - `test`: a function or method named `test_*` that is not nested in a
//!   function, and a class named `Test*` with everything inside it.
//! - The file's test marker is an import of `pytest`, `unittest`, `nose` or
//!   `hypothesis` (also inside `if` and `try` blocks at module level).
//! - `.pyi` stubs go through the same code. `doc` is not set (docstrings are
//!   strings, not comments).

use atlas_core::{Lang, SymbolKind};
use tree_sitter::Node;

use super::{FileState, LangSpec, no_imports, plain_refine, plain_scope_name, text};
use crate::Symbol;

pub static SPEC: LangSpec = LangSpec {
    lang: Lang::Python,
    language: || tree_sitter_python::LANGUAGE.into(),
    symbols_query: include_str!("../../queries/python/symbols.scm"),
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
const TEST_MODULES: &[&str] = &["pytest", "unittest", "nose", "hypothesis"];

/// Stands in `exported_names` for "the module assigns a literal to `__all__`".
const ALL_MARKER: &str = "\0__all__";
/// Stands in for "some `__all__` assignment is not a literal list or tuple".
const DYNAMIC_ALL: &str = "\0__all__dynamic";

/// The bare definition inside a decorated one is covered by the wrapper.
fn skip(def: Node<'_>, _kind: SymbolKind, _src: &[u8]) -> bool {
    matches!(def.kind(), "function_definition" | "class_definition")
        && def
            .parent()
            .is_some_and(|p| p.kind() == "decorated_definition")
}

fn is_dunder(name: &str) -> bool {
    name.len() > 4 && name.starts_with("__") && name.ends_with("__")
}

fn decorate(def: Node<'_>, src: &[u8], sym: &mut Symbol, file: &mut FileState) {
    // The signature of a decorated definition starts at `def`, not at `@`.
    if def.kind() == "decorated_definition"
        && let Some(inner) = def.child_by_field_name("definition")
    {
        let end = (sym.sig.1 as usize).max(inner.start_byte());
        let s = crate::extract::span(src, inner.start_byte(), end, inner.start_position().row);
        sym.sig = s.bytes;
        sym.sig_lines = s.lines;
    }

    // Nearest enclosing definition, and whether any enclosing class is a test class.
    let mut nearest: Option<&'static str> = None;
    let mut in_test_class = false;
    let mut in_function = false;
    let mut up = def.parent();
    while let Some(p) = up {
        match p.kind() {
            "function_definition" => {
                in_function = true;
                nearest.get_or_insert("function");
            }
            "class_definition" => {
                nearest.get_or_insert("class");
                if p.child_by_field_name("name")
                    .is_some_and(|n| text(n, src).starts_with("Test"))
                {
                    in_test_class = true;
                }
            }
            _ => {}
        }
        up = p.parent();
    }

    if sym.kind == SymbolKind::Function && nearest == Some("class") {
        sym.kind = SymbolKind::Method;
    }
    sym.exported = match nearest {
        _ if in_function => false,
        Some(_) => is_dunder(&sym.name) || !sym.name.starts_with('_'),
        None if file.exported_names.contains(ALL_MARKER)
            && !file.exported_names.contains(DYNAMIC_ALL) =>
        {
            file.exported_names.contains(&sym.name)
        }
        None => !sym.name.starts_with('_'),
    };
    let is_def = matches!(sym.kind, SymbolKind::Function | SymbolKind::Method);
    let is_test_class = sym.kind == SymbolKind::Class && sym.name.starts_with("Test");
    sym.test = !in_function
        && (in_test_class || is_test_class || (is_def && sym.name.starts_with("test_")));
}

/// Once per file: the test marker, and the names of a literal `__all__`.
/// Reads module-level statements, and the compound statements (`if`, `try`,
/// `with`) around imports; never the inside of a definition or an expression.
fn scan_file(root: Node<'_>, src: &[u8], file: &mut FileState) {
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        let mut c = n.walk();
        for ch in n.named_children(&mut c) {
            match ch.kind() {
                "import_statement" => {
                    let mut ic = ch.walk();
                    for name in ch.children_by_field_name("name", &mut ic) {
                        let dotted = if name.kind() == "aliased_import" {
                            name.child_by_field_name("name")
                        } else {
                            Some(name)
                        };
                        if let Some(d) = dotted {
                            note_module(d, src, file);
                        }
                    }
                }
                "import_from_statement" => {
                    if let Some(m) = ch.child_by_field_name("module_name") {
                        note_module(m, src, file);
                    }
                }
                "expression_statement" if n.kind() == "module" => {
                    if let Some(e) = ch.named_child(0) {
                        note_all(e, src, file);
                    }
                }
                "if_statement"
                | "elif_clause"
                | "else_clause"
                | "try_statement"
                | "except_clause"
                | "except_group_clause"
                | "finally_clause"
                | "with_statement"
                | "block" => stack.push(ch),
                _ => {}
            }
        }
    }
}

/// `pytest`, `pytest.mark`, `unittest.mock`: the first component decides.
fn note_module(m: Node<'_>, src: &[u8], file: &mut FileState) {
    if m.kind() != "dotted_name" {
        return;
    }
    let t = text(m, src);
    let first = t.split('.').next().unwrap_or("").trim();
    if TEST_MODULES.contains(&first) {
        file.has_test_marker = true;
    }
}

/// `__all__ = [...]`, `__all__ = (...)` and `__all__ += [...]`.
fn note_all(e: Node<'_>, src: &[u8], file: &mut FileState) {
    if !matches!(e.kind(), "assignment" | "augmented_assignment") {
        return;
    }
    let (Some(left), Some(right)) = (
        e.child_by_field_name("left"),
        e.child_by_field_name("right"),
    ) else {
        return;
    };
    if left.kind() != "identifier" || text(left, src) != "__all__" {
        return;
    }
    if !matches!(right.kind(), "list" | "tuple") {
        file.exported_names.insert(DYNAMIC_ALL.to_owned());
        return;
    }
    file.exported_names.insert(ALL_MARKER.to_owned());
    let mut c = right.walk();
    for s in right.named_children(&mut c) {
        if s.kind() != "string" {
            continue;
        }
        let mut sc = s.walk();
        let mut parts = s
            .named_children(&mut sc)
            .filter(|p| p.kind() == "string_content");
        let (Some(content), None) = (parts.next(), parts.next()) else {
            continue;
        };
        // An f-string, a byte string or a string with escapes is not a plain name.
        let plain = text(s, src).starts_with(['"', '\''])
            && s.named_children(&mut s.walk())
                .all(|p| matches!(p.kind(), "string_content" | "string_start" | "string_end"));
        if !plain {
            continue;
        }
        file.exported_names.insert(text(content, src));
    }
}
