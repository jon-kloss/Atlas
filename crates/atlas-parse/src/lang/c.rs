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
    node.named_children(&mut cursor)
        .take_while(|n| n.kind() != "compound_statement")
        .any(|n| n.kind() == kind && &src[n.byte_range()] == word)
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
        _ => false,
    }
}

fn decorate(node: Node<'_>, src: &[u8], sym: &mut Symbol, _: &mut FileState) {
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
        let mut cursor = decl.walk();
        let multiple = decl
            .children_by_field_name("declarator", &mut cursor)
            .nth(1)
            .is_some();
        let inline = decl
            .child_by_field_name("type")
            .is_some_and(|ty| ty.child_by_field_name("body").is_some());
        if !multiple && !inline {
            sym.bytes = (decl.start_byte() as u32, decl.end_byte() as u32);
            sym.start_line = decl.start_position().row as u32 + 1;
            sym.end_line = decl.end_position().row as u32 + 1;
            sym.sig = sym.bytes;
            sym.sig_lines = (sym.start_line, sym.end_line);
        }
    }
    // Only functions and objects have external linkage. A header prototype
    // and a definition are separate navigable sites even in the same file.
    sym.exported = matches!(decl.kind(), "function_definition" | "declaration")
        && file_scope(decl)
        && !has_specifier(decl, src, "storage_class_specifier", b"static");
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
