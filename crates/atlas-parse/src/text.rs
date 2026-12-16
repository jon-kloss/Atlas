//! Words per symbol for the full-text index (decision 0029, story #315).
//!
//! One walk of the parsed tree collects identifiers, comments and string
//! contents and gives each to the innermost symbol whose byte range holds
//! it, or to the file's remainder row. Each column of a row holds the
//! row's words ([`atlas_core::text`]) once, in order of first appearance,
//! joined by spaces: the index is `detail=column`, which keeps no counts,
//! so a repeat would only cost space.
//!
//! The text is repository data (SDD 20): it is only ever bound as an SQL
//! parameter, never read as a query.

use std::collections::HashSet;
use std::hash::{BuildHasher, Hasher};
use std::time::Instant;

use atlas_core::Lang;
use atlas_core::text::{token_words_with, tokens};
use tree_sitter::{Node, Tree};

use crate::{ParseOutput, Symbol, ThreadCtx};

/// Largest column of one row, in bytes; words past it are cut and counted.
pub const MAX_FIELD_BYTES: usize = 64 * 1024;

/// The words of one symbol, or of the file outside every symbol.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextRow {
    /// Index into [`crate::FileParse::symbols`]; `None` for the file's
    /// remainder.
    pub symbol: Option<u32>,
    /// Identifiers with their sub-words.
    pub ident: String,
    /// Comment text, and Python docstrings (string statements).
    pub comment: String,
    /// String literal contents.
    pub string: String,
}

/// The rows of one file. Only rows with at least one word are kept; the
/// remainder row, when there is one, comes first, then symbols in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileText {
    pub rows: Vec<TextRow>,
    /// Tokens dropped as longer than [`atlas_core::text::MAX_WORD_BYTES`].
    pub long_tokens: u32,
    /// Words dropped because their column was full ([`MAX_FIELD_BYTES`]).
    pub cut_words: u32,
}

/// Node kinds read as identifiers in `lang`'s grammar.
pub(crate) fn ident_kinds(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &[
            "identifier",
            "type_identifier",
            "field_identifier",
            "shorthand_field_identifier",
        ],
        Lang::Python => &["identifier"],
        Lang::C => &[
            "identifier",
            "type_identifier",
            "field_identifier",
            "statement_identifier",
        ],
        Lang::JavaScript => &[
            "identifier",
            "property_identifier",
            "shorthand_property_identifier",
            "shorthand_property_identifier_pattern",
            "private_property_identifier",
            "statement_identifier",
        ],
        Lang::TypeScript | Lang::Tsx => &[
            "identifier",
            "type_identifier",
            "property_identifier",
            "shorthand_property_identifier",
            "shorthand_property_identifier_pattern",
            "private_property_identifier",
            "statement_identifier",
        ],
        _ => &[],
    }
}

/// Node kinds holding the contents of a string literal (without quotes or
/// escapes) in `lang`'s grammar, and JSX text.
pub(crate) fn string_kinds(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust | Lang::Python => &["string_content"],
        Lang::C => &["string_content", "system_lib_string"],
        Lang::JavaScript | Lang::Tsx => &["string_fragment", "jsx_text"],
        Lang::TypeScript => &["string_fragment"],
        _ => &[],
    }
}

/// Grammar node kind ids for one language.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextKinds {
    pub ident: Vec<u16>,
    pub string: Vec<u16>,
    /// `expression_statement` in Python: a string standing alone as a
    /// statement is a docstring, read as a comment.
    pub doc_statement: Option<u16>,
}

impl TextKinds {
    pub(crate) fn new(lang: Lang, language: &tree_sitter::Language) -> Self {
        let ids = |kinds: &[&str]| {
            kinds
                .iter()
                .map(|k| language.id_for_node_kind(k, true))
                .filter(|&id| id != 0)
                .collect()
        };
        TextKinds {
            ident: ids(ident_kinds(lang)),
            string: ids(string_kinds(lang)),
            doc_statement: (lang == Lang::Python)
                .then(|| language.id_for_node_kind("expression_statement", true))
                .filter(|&id| id != 0),
        }
    }
}

#[derive(Clone, Copy)]
enum Col {
    Ident = 0,
    Comment = 1,
    String = 2,
}

#[derive(Default)]
struct Acc {
    cols: [String; 3],
}

struct Builder {
    /// `rows[0]` is the remainder; `rows[i + 1]` is symbol `i`.
    rows: Vec<Option<Box<Acc>>>,
    /// Words already written, as hashes of (row, column, word): no string
    /// is allocated per word. A 64-bit collision inside one file would drop
    /// a word; the hasher has fixed keys, so it is the same on every run.
    seen: HashSet<u64>,
    hasher: std::hash::BuildHasherDefault<std::hash::DefaultHasher>,
    buf: String,
    long_tokens: u32,
    cut_words: u32,
}

impl Builder {
    fn add(&mut self, row: usize, col: Col, text: &str) {
        let acc = self.rows[row].get_or_insert_with(Box::default);
        let c = col as usize;
        let (seen, hasher) = (&mut self.seen, &self.hasher);
        for tok in tokens(text) {
            let kept = token_words_with(tok, &mut self.buf, |w| {
                let mut h = hasher.build_hasher();
                h.write_usize(row);
                h.write_usize(c);
                h.write(w.as_bytes());
                if !seen.insert(h.finish()) {
                    return;
                }
                let out = &mut acc.cols[c];
                if out.len() + w.len() + 1 > MAX_FIELD_BYTES {
                    self.cut_words += 1;
                    return;
                }
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(w);
            });
            if !kept {
                self.long_tokens += 1;
            }
        }
    }
}

/// The words of a parsed file, by symbol. `symbols` are the file's symbols
/// in source order, outer before inner (as [`crate::extract_file`] returns
/// them); only their byte ranges are read. `None` when the walk runs past
/// `deadline` (#553).
pub(crate) fn extract(
    tree: &Tree,
    bytes: &[u8],
    symbols: &[Symbol],
    kinds: &TextKinds,
    comment_ids: &[u16],
    deadline: Instant,
) -> Option<FileText> {
    let mut b = Builder {
        rows: (0..=symbols.len()).map(|_| None).collect(),
        seen: HashSet::new(),
        hasher: std::hash::BuildHasherDefault::default(),
        buf: String::new(),
        long_tokens: 0,
        cut_words: 0,
    };
    // Open symbols, innermost last, as indexes into `symbols`.
    let mut stack: Vec<usize> = Vec::new();
    let mut next = 0;
    let owner = |start: usize, stack: &mut Vec<usize>, next: &mut usize| -> usize {
        while *next < symbols.len() && symbols[*next].bytes.0 as usize <= start {
            let s = symbols[*next].bytes.0 as usize;
            while stack
                .last()
                .is_some_and(|&t| symbols[t].bytes.1 as usize <= s)
            {
                stack.pop();
            }
            stack.push(*next);
            *next += 1;
        }
        while stack
            .last()
            .is_some_and(|&t| symbols[t].bytes.1 as usize <= start)
        {
            stack.pop();
        }
        stack.last().map_or(0, |&t| t + 1)
    };

    // Doc comments are written before their symbol, outside its range.
    let mut docs: Vec<(usize, usize, usize)> = symbols
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.doc.map(|d| (d.bytes.0 as usize, d.bytes.1 as usize, i)))
        .collect();
    docs.sort_unstable();
    let doc_owner = |start: usize| -> Option<usize> {
        let k = docs.partition_point(|d| d.0 <= start);
        docs[..k]
            .iter()
            .rev()
            .find(|d| start < d.1)
            .map(|d| d.2 + 1)
    };

    let mut cur = tree.root_node().walk();
    let mut steps = 0u32;
    'walk: loop {
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(DEADLINE_STRIDE) && Instant::now() >= deadline {
            return None;
        }
        let n = cur.node();
        let id = n.kind_id();
        let leaf = if comment_ids.contains(&id) && !n.is_error() {
            Some(Col::Comment)
        } else if kinds.string.contains(&id) {
            Some(if is_doc_string(n, kinds) {
                Col::Comment
            } else {
                Col::String
            })
        } else if kinds.ident.contains(&id) {
            Some(Col::Ident)
        } else {
            None
        };
        match leaf {
            Some(col) => {
                let at = n.start_byte();
                let row = owner(at, &mut stack, &mut next);
                let row = match col {
                    Col::Comment => doc_owner(at).unwrap_or(row),
                    _ => row,
                };
                let text = String::from_utf8_lossy(&bytes[n.byte_range()]);
                b.add(row, col, &text);
            }
            None if cur.goto_first_child() => continue,
            None => {}
        }
        loop {
            if cur.goto_next_sibling() {
                break;
            }
            if !cur.goto_parent() {
                break 'walk;
            }
        }
    }

    let mut rows = Vec::new();
    for (i, acc) in b.rows.into_iter().enumerate() {
        let Some(acc) = acc else { continue };
        let [ident, comment, string] = acc.cols;
        if ident.is_empty() && comment.is_empty() && string.is_empty() {
            continue;
        }
        rows.push(TextRow {
            symbol: i
                .checked_sub(1)
                .map(|s| u32::try_from(s).unwrap_or(u32::MAX)),
            ident,
            comment,
            string,
        });
    }
    Some(FileText {
        rows,
        long_tokens: b.long_tokens,
        cut_words: b.cut_words,
    })
}

/// The lines of one symbol's row: its definition, and its doc comment
/// when the parser found one ([`Symbol::doc`]), which is written before the
/// definition and so outside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSpan {
    /// 1-based, inclusive lines of the definition.
    pub lines: (u32, u32),
    /// 1-based, inclusive lines of the doc comment.
    pub doc: Option<(u32, u32)>,
}

impl From<&Symbol> for RowSpan {
    fn from(s: &Symbol) -> Self {
        RowSpan {
            lines: (s.start_line, s.end_line),
            doc: s.doc.map(|d| d.lines),
        }
    }
}

/// Whether parsing `bytes` as `lang` can give a symbol a doc comment
/// ([`Symbol::doc`]). `false` means none can, so a caller that wants only
/// the doc ranges need not parse: only Rust (an outer doc comment, `///` or
/// `/**`) and JavaScript and TypeScript (a JSDoc comment, `/**`) find docs.
/// A cheap byte search that may say `true` for a file without one.
pub fn may_have_docs(lang: Lang, bytes: &[u8]) -> bool {
    let has = |m: &[u8]| bytes.windows(m.len()).any(|w| w == m);
    match lang {
        Lang::Rust => has(b"///") || has(b"/**"),
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => has(b"/**"),
        _ => false,
    }
}

/// The row each of a file's `lines` lines belongs to, at line grain: an
/// index into `spans`, or `None` for the file's remainder row. The rule is
/// [`extract`]'s, one line at a time: a line of a doc comment belongs to
/// that doc's symbol (the latest doc that starts at or before it), any
/// other line to the innermost symbol whose definition holds it, else to the
/// file. `spans` are in [`extract`]'s order: source order, outer before
/// inner. Every line has exactly one row, so a hit's lines are counted over
/// the span whose words went into its row, and no line is counted twice.
///
/// The two differ only inside a line: a line holding the end of one
/// definition and the start of the next, or words that are not comments on
/// a doc line (an attribute between two doc comments), gives each word to
/// its own row while the line goes to one of them.
pub fn line_rows(spans: &[RowSpan], lines: u32) -> Vec<Option<u32>> {
    let mut out = vec![None; lines as usize];
    let mut paint = |(s, e): (u32, u32), i: usize| {
        let lo = s.max(1) as usize - 1;
        let hi = (e as usize).min(out.len());
        if lo < hi {
            let row = u32::try_from(i).ok();
            out[lo..hi].fill(row);
        }
    };
    // Outer before inner: an inner definition paints over its parent.
    for (i, s) in spans.iter().enumerate() {
        paint(s.lines, i);
    }
    // Docs last: a doc comment's words go to its symbol even inside the
    // parent's definition. Of two docs on one line, the later start wins.
    let mut docs: Vec<((u32, u32), usize)> = spans
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.doc.map(|d| (d, i)))
        .collect();
    docs.sort_unstable();
    for (d, i) in docs {
        paint(d, i);
    }
    out
}

/// How many nodes [`extract`] visits between two looks at the clock.
const DEADLINE_STRIDE: u32 = 4_096;

/// A Python string whose statement is the string alone: a docstring, or a
/// string used as a comment.
fn is_doc_string(content: Node<'_>, kinds: &TextKinds) -> bool {
    let Some(doc) = kinds.doc_statement else {
        return false;
    };
    content
        .parent()
        .and_then(|s| s.parent())
        .is_some_and(|st| st.kind_id() == doc && st.named_child_count() == 1)
}

/// The words of a file whose symbols are already known, from a parse cache
/// hit: parses `bytes` again (the cache keeps no tree) and walks it. Empty
/// when the file has no grammar, is too deeply nested, or the parse runs
/// past [`ThreadCtx::timeout`] or the walk does.
pub fn extract_text(
    ctx: &mut ThreadCtx<'_>,
    lang: Lang,
    bytes: &[u8],
    symbols: &[Symbol],
) -> FileText {
    let mut out = ParseOutput::default();
    let Some((tree, deadline)) = ctx.parse_tree(lang, bytes, &mut out) else {
        return FileText::default();
    };
    let Some(s) = ctx.queries.get(lang) else {
        return FileText::default();
    };
    extract(
        &tree,
        bytes,
        symbols,
        &s.text_kinds,
        &s.comment_ids,
        deadline,
    )
    .unwrap_or_default()
}
