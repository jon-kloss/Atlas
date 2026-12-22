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
pub mod edge_cases;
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
    fingerprints, language,
};
pub use lines::{
    LineCounts, VERY_LARGE_LINES, count_lines, count_lines_plain, count_lines_unparsed,
};
pub use problems::{MAX_ERRORS_COUNTED, ParseProblem};
pub use symbols::{FileParse, Span, Symbol};
pub use text::{FileText, RowSpan, TextRow, extract_text, line_rows, may_have_docs};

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
    /// The deadline check of the last file's symbol query; `None` when the
    /// file never reached the query.
    #[cfg(test)]
    pub(crate) last_query: Option<QueryDeadline>,
}

/// Progress check for a symbol query: halt at the first callback at or past
/// the file's deadline. tree-sitter calls it only once every 1,000 cursor
/// steps, and a step can scan every later sibling of the node it enters (on
/// an error node with 200,000 punctuation children that is the whole row),
/// so that first callback can come well after the deadline; it is still the
/// earliest point at which a query can stop (#499).
#[derive(Clone, Copy, Debug)]
pub(crate) struct QueryDeadline {
    deadline: Instant,
    pub(crate) timed_out: bool,
    /// Callbacks made, before and past the deadline.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) calls: u32,
    /// How long after the deadline the halting callback came.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) late_by: Option<Duration>,
}

impl QueryDeadline {
    pub(crate) fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            timed_out: false,
            calls: 0,
            late_by: None,
        }
    }

    pub(crate) fn check(&mut self) -> ControlFlow<()> {
        self.calls += 1;
        let now = Instant::now();
        if now >= self.deadline {
            self.timed_out = true;
            self.late_by.get_or_insert(now - self.deadline);
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }
}

/// Default per-file parse limit. Every stage stops within a few
/// milliseconds of it; what can follow is freeing memory, which cannot be
/// interrupted: `Parser::reset` after a cancelled parse and the tree drop
/// took up to about 0.3 s together on 2 MB inputs (the walk's parse size
/// limit) in release on a 4 vCPU Xeon (#553).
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
            #[cfg(test)]
            last_query: None,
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
    /// of the error subtrees, only when the tree has one). Returns the tree
    /// with the file's deadline, for later stages to share.
    fn run(
        &mut self,
        lang: Lang,
        bytes: &[u8],
        problems: bool,
        mut on_symbol: impl FnMut(&[u8]),
    ) -> (ParseOutput, Option<ParseProblem>, Option<(Tree, Instant)>) {
        let mut out = ParseOutput {
            bytes: bytes.len() as u64,
            ..ParseOutput::default()
        };
        #[cfg(test)]
        {
            self.last_query = None;
        }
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
        let mut check = QueryDeadline::new(deadline);
        let mut query_progress = |_: &tree_sitter::QueryCursorState| check.check();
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
        #[cfg(test)]
        {
            self.last_query = Some(check);
        }
        if check.timed_out {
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
        (out, problem, Some((tree, deadline)))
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

#[cfg(test)]
mod deadline_tests {
    use super::*;

    /// One error node with 200,000 anonymous children: the parse is quick,
    /// but the symbol query runs for minutes, so the deadline always passes
    /// inside the query (#499).
    fn flood() -> Vec<u8> {
        "(".repeat(200_000).into_bytes()
    }

    /// A long limit, so the parse finishes before it even in a slow debug
    /// build and the deadline is reached by the query.
    fn ctx(q: &Queries) -> ThreadCtx<'_> {
        let mut ctx = ThreadCtx::new(q);
        ctx.timeout = Duration::from_secs(3);
        ctx.max_nesting = usize::MAX;
        ctx
    }

    /// The query reached the deadline and stopped at the first callback
    /// past it. tree-sitter calls back once every 1,000 cursor steps; the
    /// halting callback must come within the 5 s bound of the
    /// `deep_nesting_honours_the_per_file_limit` test.
    fn assert_halted_at_first_callback(check: Option<QueryDeadline>) {
        let check = check.expect("the parse finished and the query ran");
        assert!(check.timed_out, "{check:?}");
        assert!(check.calls >= 1, "{check:?}");
        let late = check.late_by.expect("halted past the deadline");
        assert!(late < Duration::from_secs(5), "{check:?}");
    }

    #[test]
    fn count_query_halts_at_the_first_callback_past_the_deadline() {
        let q = Queries::new().unwrap();
        let mut ctx = ctx(&q);
        let out = parse_file(&mut ctx, Lang::JavaScript, &flood());
        assert_halted_at_first_callback(ctx.last_query);
        assert!(out.parsed && out.timed_out, "{out:?}");
        assert_eq!(out.symbols, 0);
        // The next file starts with a fresh check.
        let out = parse_file(&mut ctx, Lang::C, b"int f(void){return 0;}");
        assert!(!out.timed_out && out.symbols == 1);
        let check = ctx.last_query.unwrap();
        assert!(!check.timed_out && check.late_by.is_none());
        // A file that never reaches the query leaves no check behind.
        ctx.max_nesting = 1;
        let out = parse_file(&mut ctx, Lang::C, b"int f(void){{return 0;}}");
        assert!(out.too_deep);
        assert!(ctx.last_query.is_none());
    }

    #[test]
    fn extract_query_halts_at_the_first_callback_past_the_deadline() {
        let q = Queries::new().unwrap();
        let mut ctx = ctx(&q);
        ctx.refs = true;
        let f = extract_file(&mut ctx, Lang::JavaScript, &flood());
        assert_halted_at_first_callback(ctx.last_query);
        assert!(f.outcome.parsed && f.outcome.timed_out, "{:?}", f.outcome);
        assert!(f.symbols.is_empty());
        assert_eq!(f.problem, Some(ParseProblem::TimedOut));
    }

    /// The walks for words and for comment lines stop at a deadline that
    /// has passed, and match the unbounded results before it (#553).
    #[test]
    fn text_and_line_walks_stop_at_the_deadline() {
        let q = Queries::new().unwrap();
        let mut ctx = ctx(&q);
        let src = "// note\nlet a = `x`; /* c */\n".repeat(5_000).into_bytes();
        let mut out = ParseOutput::default();
        let (tree, _) = ctx.parse_tree(Lang::JavaScript, &src, &mut out).unwrap();
        let s = q.get(Lang::JavaScript).unwrap();
        let later = Instant::now() + Duration::from_secs(600);
        let passed = Instant::now();

        let full = count_lines(&tree, &src, &s.comment_ids);
        assert_eq!(full.comment, 5_000);
        let bounded = lines::count_lines_until(&tree, &src, &s.comment_ids, later);
        assert_eq!(bounded, Some(full));
        assert_eq!(
            lines::count_lines_until(&tree, &src, &s.comment_ids, passed),
            None
        );

        let words = text::extract(&tree, &src, &[], &s.text_kinds, &s.comment_ids, later);
        assert!(words.is_some_and(|w| !w.rows.is_empty()));
        let words = text::extract(&tree, &src, &[], &s.text_kinds, &s.comment_ids, passed);
        assert!(words.is_none());
    }

    #[test]
    fn deadline_check_breaks_only_past_the_deadline() {
        let mut check = QueryDeadline::new(Instant::now() + Duration::from_secs(60));
        assert_eq!(check.check(), ControlFlow::Continue(()));
        assert!(!check.timed_out && check.late_by.is_none() && check.calls == 1);
        let mut check = QueryDeadline::new(Instant::now());
        assert_eq!(check.check(), ControlFlow::Break(()));
        assert!(check.timed_out && check.late_by.is_some() && check.calls == 1);
    }
}
