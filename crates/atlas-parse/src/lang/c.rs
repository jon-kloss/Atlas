//! C translation units and headers. Query both arms of conditional compilation
//! as written. We neither run the preprocessor nor open include paths.

use atlas_core::{Import, ImportForm, Lang, SymbolKind};
use tree_sitter::Node;

use super::{
    FileState, LangSpec, RawImport, RefMatch, RefState, plain_refine, plain_scope_name, text,
};
use crate::Symbol;

pub static SPEC: LangSpec = LangSpec {
    lang: Lang::C,
    language: || tree_sitter_c::LANGUAGE.into(),
    symbols_query: include_str!("../../queries/c/symbols.scm"),
    separator: ".",
    scope_name: plain_scope_name,
    decorate,
    skip,
    scan_file: |_, _, _| {},
    refs_query: Some(include_str!("../../queries/c/refs.scm")),
    imports,
    refine,
    macro_refs: None,
};

/// Conditional branches, including header guards, do not introduce a scope.
fn file_scope(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "translation_unit" => return true,
            "preproc_if" | "preproc_ifdef" | "preproc_else" | "preproc_elif"
            | "preproc_elifdef" => {
                node = parent;
            }
            _ => break,
        }
    }
    false
}

fn has_specifier(node: Node<'_>, src: &[u8], kind: &str, word: &[u8]) -> bool {
    let mut cursor = node.walk();
    let first = node.child_by_field_name("declarator");
    node.named_children(&mut cursor)
        .take_while(|n| Some(*n) != first)
        .any(|n| n.kind() == kind && &src[n.byte_range()] == word)
}

fn multiple(decl: Node<'_>) -> bool {
    let mut cursor = decl.walk();
    decl.children_by_field_name("declarator", &mut cursor)
        .nth(1)
        .is_some()
}

fn skip(node: Node<'_>, kind: SymbolKind, src: &[u8]) -> bool {
    match kind {
        // A bare "struct S;" declares a tag. In "struct S *p;" it is a use.
        SymbolKind::Struct | SymbolKind::Enum => {
            node.child_by_field_name("body").is_none() && !file_scope(node)
        }
        SymbolKind::Constant if matches!(node.kind(), "identifier" | "init_declarator") => {
            !node.parent().is_some_and(|decl| {
                file_scope(decl) && has_specifier(decl, src, "type_qualifier", b"const")
            })
        }
        // For a single anonymous typedef keep only the whole-definition match.
        SymbolKind::Type if node.kind() == "type_definition" => multiple(node),
        SymbolKind::Type if node.kind() == "type_identifier" => node.parent().is_some_and(|decl| {
            !multiple(decl)
                && decl.child_by_field_name("type").is_some_and(|ty| {
                    ty.child_by_field_name("body").is_some()
                        && ty.child_by_field_name("name").is_none()
                })
        }),
        _ => false,
    }
}

fn decorate(node: Node<'_>, src: &[u8], sym: &mut Symbol, file: &mut FileState) {
    let mut decl = node;
    if let Some(parent) = node.parent()
        && matches!(parent.kind(), "declaration" | "type_definition")
        && !matches!(
            node.kind(),
            "struct_specifier" | "union_specifier" | "enum_specifier"
        )
    {
        decl = parent;
        // A lone declarator owns its return type and storage class too.
        // A list needs disjoint ranges. Likewise, keep an inline tag definition
        // beside the alias rather than overlapping it (typedef struct S {...} T).
        let inline = decl
            .child_by_field_name("type")
            .is_some_and(|ty| ty.child_by_field_name("body").is_some());
        if !multiple(decl) && !inline {
            sym.bytes = (decl.start_byte() as u32, decl.end_byte() as u32);
            sym.start_line = decl.start_position().row as u32 + 1;
            sym.end_line = decl.end_position().row as u32 + 1;
            let mut end = decl.end_byte();
            if sym.kind != SymbolKind::Function
                && let Some(i) = src[decl.byte_range()].iter().position(|&b| b == b'\n')
            {
                end = decl.start_byte() + i;
            }
            let sig = crate::extract::span(src, decl.start_byte(), end, decl.start_position().row);
            sym.sig = sig.bytes;
            sym.sig_lines = sig.lines;
        }
    }
    // Only functions and objects have external linkage. A header prototype
    // and a definition are separate navigable sites even in the same file.
    if !matches!(decl.kind(), "function_definition" | "declaration") || !file_scope(decl) {
        return;
    }
    if has_specifier(decl, src, "storage_class_specifier", b"static") {
        // A later definition inherits the prototype's linkage, except in a
        // different arm of the conditional that contains the prototype.
        if sym.kind == SymbolKind::Function
            && let Some(parent) = decl.parent()
        {
            let end = parent
                .child_by_field_name("alternative")
                .map_or(parent.end_byte(), |alt| alt.start_byte());
            let until = file.c_statics.entry(sym.name.clone()).or_default();
            *until = (*until).max(end);
        }
        return;
    }
    sym.exported = file
        .c_statics
        .get(&sym.name)
        .is_none_or(|&end| decl.start_byte() >= end);
}

fn imports(node: Node<'_>, src: &[u8], out: &mut Vec<RawImport>) {
    let Some(path) = node.child_by_field_name("path") else {
        return;
    };
    if !matches!(path.kind(), "string_literal" | "system_lib_string") || path.has_error() {
        return;
    }
    // Preserve delimiters: "x.h" and <x.h> have different search rules.
    out.push(RawImport {
        at: node.start_byte(),
        import: Import {
            module: text(path, src),
            form: ImportForm::Glob,
            level: 0,
            names: Vec::new(),
            scope: None,
            line: node.start_position().row as u32 + 1,
        },
    });
}

fn refine(m: &RefMatch<'_>, src: &[u8], state: &mut RefState) -> Option<String> {
    // The grammar aliases calls in #if and #include to call_expression.
    // These are preprocessor expressions, never runtime invocations.
    if m.name.is_missing()
        || (m.node.kind() == "call_expression" && m.node.grammar_id() != m.node.kind_id())
    {
        return None;
    }
    plain_refine(m, src, state)
}
