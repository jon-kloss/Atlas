//! Stage 3 of the index pipeline (SDD 18.2): parse files in parallel with
//! tree-sitter and run one symbol query per parsed file.
//!
//! M0 scope: count symbols only. Nothing is stored, no references, no
//! complexity, no error graph (those are M1 and later). Project code is never
//! executed (SDD 2): only the grammars compiled into this binary run.

mod driver;
mod grammar;

pub use driver::{LangStats, MAX_THREADS, ParseStats, default_threads, parse_all, resolve_threads};
pub use grammar::{Queries, language};

use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use atlas_walk::Lang;
use tree_sitter::{ParseOptions, Parser, QueryCursor, QueryCursorOptions, StreamingIterator};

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
}

/// Per-thread parser state: one [`Parser`] and one [`QueryCursor`], reused for
/// every file the thread handles. Compiled queries are shared by reference.
pub struct ThreadCtx<'q> {
    queries: &'q Queries,
    parser: Parser,
    cursor: QueryCursor,
    current: Option<Lang>,
    /// Wall-clock limit for parsing one file.
    pub timeout: Duration,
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
        }
    }

    fn run(&mut self, lang: Lang, bytes: &[u8], mut on_symbol: impl FnMut(&[u8])) -> ParseOutput {
        let mut out = ParseOutput {
            bytes: bytes.len() as u64,
            ..ParseOutput::default()
        };
        let Some(support) = self.queries.get(lang) else {
            return out;
        };
        if self.current != Some(lang) {
            if self.parser.set_language(&support.language).is_err() {
                self.current = None;
                return out;
            }
            self.current = Some(lang);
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
            return out;
        };
        out.error_nodes = tree.root_node().has_error();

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
        out
    }
}

/// Parse `bytes` as `lang` and run the language's symbol query.
///
/// Files are bytes, not text: invalid UTF-8 is accepted. A language without a
/// grammar returns `parsed: false`.
pub fn parse_file(ctx: &mut ThreadCtx<'_>, lang: Lang, bytes: &[u8]) -> ParseOutput {
    ctx.run(lang, bytes, |_| {})
}

/// Like [`parse_file`] but also returns the symbol names found, in tree order.
/// For tests and tools; the benchmark path does not allocate names.
pub fn parse_file_symbols(
    ctx: &mut ThreadCtx<'_>,
    lang: Lang,
    bytes: &[u8],
) -> (ParseOutput, Vec<String>) {
    let mut names = Vec::new();
    let out = ctx.run(lang, bytes, |n| {
        names.push(String::from_utf8_lossy(n).into_owned());
    });
    if out.timed_out {
        names.clear();
    }
    (out, names)
}
