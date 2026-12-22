//! Symbol records: what one parsed file yields (SDD 18.2 stage 3, 18.4).
//!
//! Every byte range is an offset into the file's bytes exactly as read: no
//! decoding, line-ending or encoding normalisation is applied first.

use atlas_core::{FileRefs, SymbolKind};

use crate::ParseOutput;

/// A byte range and the lines it covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    /// Byte range in the file, end exclusive.
    pub bytes: (u32, u32),
    /// 1-based line range, inclusive.
    pub lines: (u32, u32),
}

/// One symbol definition found in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// The name as written, decoded as UTF-8 with replacement.
    pub name: String,
    /// The names of the enclosing definitions and scopes and this name,
    /// joined by the language's separator (`Foo::bar`, `<Foo as Trait>::bar`, `K.m`).
    pub qualified: String,
    pub kind: SymbolKind,
    /// Index into [`FileParse::symbols`] of the enclosing symbol. For a Rust
    /// method in `impl Foo`, the symbol `Foo` when it is defined in the same
    /// file (it may come later in the list).
    pub parent: Option<u32>,
    /// 1-based, inclusive lines of the whole definition. Attributes and doc
    /// comments written before the item are not part of it (see `doc`).
    pub start_line: u32,
    pub end_line: u32,
    /// Byte range of the whole definition, end exclusive.
    pub bytes: (u32, u32),
    /// Byte range of the signature: the start of the definition up to the
    /// start of its body. Without a body: the whole definition for a
    /// function or method declaration, else its first line. Trailing
    /// whitespace is not included.
    pub sig: (u32, u32),
    /// 1-based, inclusive lines of `sig`.
    pub sig_lines: (u32, u32),
    /// The doc comment written for this definition, where the language
    /// support finds one.
    pub doc: Option<Span>,
    pub exported: bool,
    pub test: bool,
    /// Cyclomatic complexity of a function or method: 1 plus its decision
    /// points (see [`crate::complexity`]). 0 for any other symbol, and for
    /// every symbol of a language that is not measured.
    pub complexity: u32,
    /// Position among the symbols of this file with the same `qualified`
    /// and `kind`, in source order (two `cfg` variants of one function get 0 and 1).
    pub ordinal: u16,
}

/// Everything [`crate::extract_file`] learns from one file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileParse {
    /// Symbols in source order (by start byte, outer before inner).
    pub symbols: Vec<Symbol>,
    /// Parse outcome; `outcome.symbols` is the number of symbols found.
    pub outcome: ParseOutput,
    /// The file itself is a test by its content (SDD 4.1 kind rule 3). For
    /// Rust: file-level `#![cfg(test)]` or a standalone test function
    /// outside both test-only and test-excluding guards.
    pub has_test_marker: bool,
    /// Line counts of the file (SDD 4.1). Zeroed only when
    /// [`crate::ThreadCtx::count_lines`] is off and the file parsed (a
    /// measuring switch, not for production use).
    pub lines: crate::LineCounts,
    /// Why the file did not parse cleanly; `None` when it did. The driver
    /// adds the problems only it can see (unreadable, too large).
    pub problem: Option<crate::ParseProblem>,
    /// Imports and references, in source order. Empty unless
    /// [`crate::ThreadCtx::refs`] was on and the language has a references
    /// query. Nothing is resolved.
    pub refs: FileRefs,
    /// Local error evidence in source order, independent of reference
    /// resolution. Empty for unsupported languages or uncertain parses.
    pub error_facts: Vec<atlas_core::failure::ErrorFact<u32>>,
    /// Macro invocations. Their arguments are read for references as
    /// written, never expanded (SDD 21), in Rust. Counted with references
    /// only.
    pub macro_invocations: u32,
    /// Cyclomatic complexity of the whole file: its functions' complexities
    /// plus the decision points outside any function. `None` for a language
    /// that is not measured and for a file that did not parse.
    pub complexity: Option<u32>,
    /// The words of the full-text index, by symbol. Empty unless
    /// [`crate::ThreadCtx::text`] was on. Not part of the cache encoding:
    /// a decoded parse has none.
    pub text: crate::FileText,
}
