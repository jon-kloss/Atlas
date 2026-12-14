//! Stage 3 of the index pipeline (SDD 18.2): parse files in parallel with
//! tree-sitter and run one symbol query per parsed file.
//!
//! [`extract_file`] and [`parse_each`] return symbol records ([`Symbol`],
//! [`FileParse`]), and with [`ThreadCtx::refs`] on ([`parse_each_refs`]) the
//! raw imports and references of each file, unresolved; [`parse_file`] and
//! [`parse_all`] only count, as in M0, and feed the index benchmark. Nothing
//! is stored here; no complexity or error graph yet. Project code is never executed (SDD 20):
//! only the grammars compiled into this binary run.

mod bindings;
pub mod cache;
pub mod complexity;
mod driver;
mod extract;
pub mod highlight;
pub mod lang;
mod lines;
mod problems;
mod refs;
mod symbols;
pub mod text;

pub use cache::{CacheKey, MemoryCache, ParseCache};
pub use driver::{
    LangStats, MAX_THREADS, ParseStats, default_threads, parse_all, parse_each, parse_each_refs,
    resolve_threads,
};
pub use extract::extract_file;
pub use lang::{
    EXTRACT_FORMAT, GRAMMAR_VERSIONS, LangSpec, Queries, RawImport, RefMatch, RefState, ScopeName,
    language,
};
pub use lines::{
    LineCounts, VERY_LARGE_LINES, count_lines, count_lines_plain, count_lines_unparsed,
};
pub use problems::{MAX_ERRORS_COUNTED, ParseProblem};
pub use symbols::{FileParse, Span, Symbol};
pub use text::{FileText, TextRow, extract_text};

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use atlas_core::Lang;
use tree_sitter::{ParseOptions, Parser, QueryCursor, QueryCursorOptions, StreamingIterator, Tree};

/// Result of parsing one file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseOutput {
    /// Symbol definitions the language's query matched.
    pub symbols: u32,
    /// The tree contains error or missing nodes (the file may still yield symbols).
    pub error_nodes: bool,
    /// Size of the input.
    pub bytes: u64,
    /// The parse or the symbol query hit the per-file time limit and was
    /// abandoned (no symbols).
    pub timed_out: bool,
    /// False when the language has no grammar in M0; nothing was parsed.
    pub parsed: bool,
    /// Bracket nesting deeper than [`MAX_NESTING`]: the file was not parsed
    /// (`parsed` is false, no symbols). See [`max_nesting`].
    pub too_deep: bool,
}

/// Deepest bracket nesting a file may have and still be parsed.
///
/// tree-sitter's C code releases its parse stack recursively (`stack_node_release`
/// in `stack.c`), one native frame per level of an ambiguous nesting such as
/// `{a:{a:{a:...`. A few tens of thousands of levels overflow a 2 MiB thread
/// stack and abort the whole process (issue #38); no tree-sitter option bounds
/// it. Real code nests a few dozen levels, so files beyond this cap are
/// reported as failed instead. 2,000 is about 10x below the measured crash
/// point on a 2 MiB stack.
pub const MAX_NESTING: usize = 2_000;

/// Largest bracket nesting depth in `bytes`, counting `(`, `[` and `{` as
/// opens and `)`, `]` and `}` as closes (floored at zero). Strings and
/// comments are not understood, so this can over-count: a valid file with
/// [`MAX_NESTING`] or more unmatched brackets inside strings or comments is
/// skipped too. Only bracket nesting is guarded: the other deep shapes tried
/// (nested JSX tags, `a<` chains, `else if` chains, long operator and ternary
/// chains, 3,000 Python indent levels) did not crash at 60,000 repeats on a
/// 2 MiB stack. One pass, no recursion, no allocation.
pub fn max_nesting(bytes: &[u8]) -> usize {
    let (mut depth, mut max) = (0usize, 0usize);
    for &b in bytes {
        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// Per-thread parser state: one [`Parser`] and one [`QueryCursor`], reused for
/// every file the thread handles. Compiled queries are shared by reference.
pub struct ThreadCtx<'q> {
    pub(crate) queries: &'q Queries,
    parser: Parser,
    pub(crate) cursor: QueryCursor,
    current: Option<Lang>,
    /// Wall-clock limit for one file: parsing, the query and, in
    /// [`extract_file`], building its symbols.
    pub timeout: Duration,
    /// Deepest bracket nesting parsed; deeper files are reported `too_deep`.
    /// This cap is the only guard for callers that do not use [`parse_all`]
    /// (which also gives its workers an 8 MiB stack); `usize::MAX` removes it.
    pub max_nesting: usize,
    /// Whether [`extract_file`] counts lines. On by default; off only to
    /// measure what counting costs.
    pub count_lines: bool,
    /// Whether [`extract_file`] also extracts imports, references and type
    /// bindings ([`FileParse::refs`]). Off by default: the open path does not pay
    /// for them. A caller that turns it on keys its parse cache with
    /// [`Queries::fingerprint_with_refs`].
    pub refs: bool,
    /// Whether [`extract_file`] also collects the words of the full-text
    /// index ([`FileParse::text`]). Off by default: the open path does not
    /// pay for them. The words are never cached ([`FileParse::encode`]
    /// leaves them out); see [`extract_text`] for a cache hit.
    pub text: bool,
}

/// Default per-file parse limit.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

impl<'q> ThreadCtx<'q> {
    pub fn new(queries: &'q Queries) -> Self {
        Self {
            queries,
            parser: Parser::new(),
            cursor: QueryCursor::new(),
            current: None,
            timeout: DEFAULT_TIMEOUT,
            max_nesting: MAX_NESTING,
            count_lines: true,
            refs: false,
            text: false,
        }
    }

    /// Parse `bytes` into a tree, filling `out`. Returns the tree and the
    /// file's deadline, or `None` when there is no grammar, the file is too
    /// deeply nested, or the parse was abandoned.
    pub(crate) fn parse_tree(
        &mut self,
        lang: Lang,
        bytes: &[u8],
        out: &mut ParseOutput,
    ) -> Option<(Tree, Instant)> {
        let support = self.queries.get(lang)?;
        if self.current != Some(lang) {
            if self.parser.set_language(&support.language).is_err() {
                self.current = None;
                return None;
            }
            self.current = Some(lang);
        }
        if max_nesting(bytes) > self.max_nesting {
            out.too_deep = true;
            return None;
        }
        out.parsed = true;

        let deadline = Instant::now() + self.timeout;
        let mut timed_out = false;
        let mut progress = |_: &tree_sitter::ParseState| {
            if Instant::now() >= deadline {
                timed_out = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let tree = self.parser.parse_with_options(
            &mut |offset, _| &bytes[offset.min(bytes.len())..],
            None,
            Some(ParseOptions::new().progress_callback(&mut progress)),
        );
        let Some(tree) = tree else {
            // Cancelled: drop the half-finished parse so the next file starts clean.
            self.parser.reset();
            out.timed_out = timed_out;
            out.parsed = timed_out;
            return None;
        };
        out.error_nodes = tree.root_node().has_error();
        Some((tree, deadline))
    }

    /// Parse and count; with `problems`, also find the syntax errors (a walk
    /// of the error subtrees, only when the tree has one).
    fn run(
        &mut self,
        lang: Lang,
        bytes: &[u8],
        problems: bool,
        mut on_symbol: impl FnMut(&[u8]),
    ) -> (ParseOutput, Option<ParseProblem>, Option<Tree>) {
        let mut out = ParseOutput {
            bytes: bytes.len() as u64,
            ..ParseOutput::default()
        };
        let queries = self.queries;
        let Some(support) = queries.get(lang) else {
            let p = problems.then(|| problems::outcome_problem(&out)).flatten();
            return (out, p, None);
        };
        let Some((tree, deadline)) = self.parse_tree(lang, bytes, &mut out) else {
            let p = problems.then(|| problems::outcome_problem(&out)).flatten();
            return (out, p, None);
        };

        let name = support.name_capture;
        // The query shares the file's deadline: on deeply nested input the
        // match search, not the parse, is where the time goes (issue #30).
        let mut query_timed_out = false;
        let mut query_progress = |_: &tree_sitter::QueryCursorState| {
            if Instant::now() >= deadline {
                query_timed_out = true;
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let mut matches = self.cursor.matches_with_options(
            &support.query,
            tree.root_node(),
            bytes,
            QueryCursorOptions::new().progress_callback(&mut query_progress),
        );
        while let Some(m) = matches.next() {
            for cap in m.captures().iter().filter(|c| c.index == name) {
                out.symbols += 1;
                on_symbol(&bytes[cap.node.byte_range()]);
            }
        }
        drop(matches);
        if query_timed_out {
            // Halted early: the symbol list is incomplete, so report none.
            out.timed_out = true;
            out.symbols = 0;
        }
        let problem = if !problems {
            None
        } else if out.timed_out {
            Some(ParseProblem::TimedOut)
        } else {
            problems::syntax_errors(&tree, deadline)
        };
        (out, problem, Some(tree))
    }
}

/// Parse `bytes` as `lang` and count the matches of the language's M0
/// counting query (`queries/<lang>/count.scm`).
///
/// Files are bytes, not text: invalid UTF-8 is accepted. A language without a
/// grammar returns `parsed: false`.
pub fn parse_file(ctx: &mut ThreadCtx<'_>, lang: Lang, bytes: &[u8]) -> ParseOutput {
    ctx.run(lang, bytes, false, |_| {}).0
}

/// Like [`parse_file`] but also returns the symbol names found, in tree order.
/// For tests and tools; the benchmark path does not allocate names.
pub fn parse_file_symbols(
    ctx: &mut ThreadCtx<'_>,
    lang: Lang,
    bytes: &[u8],
) -> (ParseOutput, Vec<String>) {
    let mut names = Vec::new();
    let (out, _, _) = ctx.run(lang, bytes, false, |n| {
        names.push(String::from_utf8_lossy(n).into_owned());
    });
    if out.timed_out {
        names.clear();
    }
    (out, names)
}
