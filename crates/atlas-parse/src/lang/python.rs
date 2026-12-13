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

use atlas_core::{Import, ImportForm, ImportedName, Lang, RefKind, SymbolKind};
use tree_sitter::Node;

use super::{
    FileState, LangSpec, RawImport, RefMatch, RefState, plain_scope_name, qualifier_text, text,
};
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
    refs_query: Some(include_str!("../../queries/python/refs.scm")),
    imports,
    refine,
    macro_refs: None,
};

/// Modules whose import marks a file as a test (SDD 4.1 kind rule 3).
const TEST_MODULES: &[&str] = &["pytest", "unittest", "nose", "hypothesis"];

/// Stands in `exported_names` for "the module assigns a literal to `__all__`".
const ALL_MARKER: &str = "\0__all__";
/// Stands in for "some `__all__` assignment is not a literal list or tuple".
const DYNAMIC_ALL: &str = "\0__all__dynamic";

/// Imports (`queries/python/refs.scm`):
/// - `import a.b` and `import a.b as c` are `Namespace`: `module` is the
///   dotted path, `names` is empty, or holds `*` as `c` with an alias. One
///   import per comma-separated item.
/// - `from a.b import c, d as e` is `Named` with `module` `a.b` and the names
///   as written; `from m import *` is `Glob` with no names.
/// - A relative import has `level` = the number of leading dots and `module`
///   = the dotted path after them, empty for `from . import x`.
/// - Whitespace inside a dotted path is dropped. `from __future__` is not an
///   import. Where the statement stands decides the scope, as for any record.
fn imports(node: Node<'_>, src: &[u8], out: &mut Vec<RawImport>) {
    let line = u32::try_from(node.start_position().row + 1).unwrap_or(u32::MAX);
    let at = node.start_byte();
    let mut c = node.walk();
    match node.kind() {
        "import_statement" => {
            for item in node.children_by_field_name("name", &mut c) {
                let (dotted, alias) = split_alias(item);
                let Some(dotted) = dotted else { continue };
                let names = alias
                    .map(|a| {
                        vec![ImportedName {
                            name: "*".to_owned(),
                            alias: Some(text(a, src)),
                        }]
                    })
                    .unwrap_or_default();
                out.push(RawImport {
                    at,
                    import: Import {
                        module: compact(dotted, src),
                        form: ImportForm::Namespace,
                        level: 0,
                        names,
                        scope: None,
                        line,
                    },
                });
            }
        }
        "import_from_statement" => {
            let (mut module, mut level) = (String::new(), 0u8);
            if let Some(m) = node.child_by_field_name("module_name") {
                if m.kind() == "relative_import" {
                    let mut mc = m.walk();
                    for p in m.children(&mut mc) {
                        match p.kind() {
                            "import_prefix" => {
                                let dots = src[p.byte_range()].iter().filter(|&&b| b == b'.');
                                level = u8::try_from(dots.count()).unwrap_or(u8::MAX);
                            }
                            "dotted_name" => module = compact(p, src),
                            _ => {}
                        }
                    }
                } else {
                    module = compact(m, src);
                }
            }
            let mut names = Vec::new();
            for item in node.children_by_field_name("name", &mut c) {
                let (dotted, alias) = split_alias(item);
                if let Some(d) = dotted {
                    names.push(ImportedName {
                        name: compact(d, src),
                        alias: alias.map(|a| text(a, src)),
                    });
                }
            }
            let glob = node.children(&mut c).any(|n| n.kind() == "wildcard_import");
            let form = if glob {
                ImportForm::Glob
            } else {
                ImportForm::Named
            };
            out.push(RawImport {
                at,
                import: Import {
                    module,
                    form,
                    level,
                    names: if glob { Vec::new() } else { names },
                    scope: None,
                    line,
                },
            });
        }
        _ => {}
    }
}

/// An import item split into its dotted name and alias (`a.b as c`).
fn split_alias(item: Node<'_>) -> (Option<Node<'_>>, Option<Node<'_>>) {
    if item.kind() == "aliased_import" {
        (
            item.child_by_field_name("name"),
            item.child_by_field_name("alias"),
        )
    } else {
        (Some(item), None)
    }
}

/// A dotted name without the whitespace Python allows inside it.
fn compact(n: Node<'_>, src: &[u8]) -> String {
    let t = text(n, src);
    if t.bytes().any(|b| b.is_ascii_whitespace()) {
        t.split_whitespace().collect()
    } else {
        t
    }
}

/// Drops what the references query cannot tell apart by shape:
/// - the name a `type X = ...` statement defines, and the names a type
///   parameter list (`class C[T]`) declares;
/// - strings in a `Literal[...]` and `Annotated[...]` metadata;
/// - a string annotation that is not one dotted name; one that is gives its
///   last segment as the name (`"pkg.Bar"`) and the rest as the qualifier.
fn refine(m: &RefMatch<'_>, src: &[u8], state: &mut RefState) -> Option<String> {
    if m.kind != RefKind::TypeUse {
        return Some(
            m.qualifier
                .map_or_else(String::new, |q| qualifier_text(q, src)),
        );
    }
    let mut ty = m.node;
    // A `|` chain counts only inside an annotation.
    while ty.kind() == "binary_operator" {
        ty = ty.parent()?;
    }
    if m.node.kind() == "binary_operator" && ty.kind() != "type" {
        return None;
    }
    if let Some(p) = ty.parent() {
        match p.kind() {
            "type_alias_statement" if p.child_by_field_name("left") == Some(ty) => return None,
            "constrained_type" if p.named_child(0) == Some(ty) => return None,
            "type_parameter" if p.parent().is_some_and(|g| g.kind() != "generic_type") => {
                return None;
            }
            _ => {}
        }
    }
    if m.name.kind() != "string_content" {
        return Some(
            m.qualifier
                .map_or_else(String::new, |q| qualifier_text(q, src)),
        );
    }
    let content = std::str::from_utf8(&src[m.name.byte_range()]).ok()?;
    let valid = !content.is_empty()
        && content.split('.').all(|s| {
            let mut ch = s.chars();
            ch.next().is_some_and(|c| c == '_' || c.is_alphabetic())
                && ch.all(|c| c == '_' || c.is_alphanumeric())
        });
    if !valid || in_literal(ty, src) {
        return None;
    }
    let cut = content.rfind('.').map_or(0, |i| i + 1);
    state.rename = Some((content[cut..].to_owned(), u32::try_from(cut).ok()?));
    Some(content[..cut.saturating_sub(1)].to_owned())
}

/// Whether the `type` node is a string that is not a type: an argument of
/// `Literal[...]`, or metadata in `Annotated[...]`.
fn in_literal(ty: Node<'_>, src: &[u8]) -> bool {
    let Some(list) = ty.parent().filter(|p| p.kind() == "type_parameter") else {
        return false;
    };
    let Some(generic) = list.parent().filter(|p| p.kind() == "generic_type") else {
        return false;
    };
    let Some(head) = generic.named_child(0) else {
        return false;
    };
    let t = text(head, src);
    // The arguments of `Annotated` after the first are metadata.
    t == "Literal"
        || t.ends_with(".Literal")
        || ((t == "Annotated" || t.ends_with(".Annotated")) && list.named_child(0) != Some(ty))
}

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
