//! Function edge cases (SDD 8.3). Like `extract_text`, this can run on demand
//! with cached symbols. Only offsets are kept. A caller quotes the same source
//! snapshot, without caching copies of source lines or executing project code.

mod conditions;

use std::sync::OnceLock;
use std::time::Instant;

use atlas_core::{Lang, SymbolKind};
use tree_sitter::{Node, Query, QueryCursorOptions, StreamingIterator};

use crate::{ParseOutput, ParseProblem, QueryDeadline, Span, Symbol, ThreadCtx};

/// Tie order when one condition is evidence for more than one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Guard,
    EarlyReturn,
    Validation,
    SpecialConstant,
    Null,
    Empty,
    Boundary,
    FeatureFlag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeCase {
    /// Index in the file's source-ordered symbol list.
    pub owner: u32,
    pub kind: Kind,
    /// The condition, tested expression, case pattern or return itself.
    pub span: Span,
    /// Only for validation by direct equality to a literal. No guesses for
    /// ranges, predicate calls, compound tests or the inverse of a condition.
    pub rejected: Option<Span>,
}

const LINE_LIMIT: usize = 240;

impl EdgeCase {
    /// Quote the first line of evidence verbatim (without CR/LF). On a long
    /// line keep at most 240 UTF-8 bytes around the start of the evidence.
    pub fn excerpt<'a>(&self, source: &'a str) -> Option<&'a str> {
        let (start, end) = self.span.bytes;
        let at = start as usize;
        source.get(at..end as usize)?;
        let left = source.ceil_char_boundary(at.saturating_sub(LINE_LIMIT));
        let prefix = &source[left..at];
        let mut from = prefix.rfind('\n').map_or(left, |i| left + i + 1);
        let right = source.floor_char_boundary(at.saturating_add(LINE_LIMIT).min(source.len()));
        let rest = &source[at..right];
        let end = at + rest.find(['\r', '\n']).unwrap_or(rest.len());
        if end - from > LINE_LIMIT {
            from = from.max(source.ceil_char_boundary(at.saturating_sub(LINE_LIMIT / 4)));
        }
        let to = source.floor_char_boundary(from.saturating_add(LINE_LIMIT).min(end));
        source.get(from..to)
    }
}

fn query(lang: Lang) -> Option<&'static Query> {
    static RUST: OnceLock<Query> = OnceLock::new();
    static PYTHON: OnceLock<Query> = OnceLock::new();
    static JS: OnceLock<Query> = OnceLock::new();
    static TS: OnceLock<Query> = OnceLock::new();
    static TSX: OnceLock<Query> = OnceLock::new();
    const WEB: &str = include_str!("../../queries/javascript/edge_cases.scm");
    let (slot, source) = match lang {
        Lang::Rust => (&RUST, include_str!("../../queries/rust/edge_cases.scm")),
        Lang::Python => (&PYTHON, include_str!("../../queries/python/edge_cases.scm")),
        Lang::JavaScript => (&JS, WEB),
        Lang::TypeScript => (&TS, WEB),
        Lang::Tsx => (&TSX, WEB),
        _ => return None,
    };
    let grammar = crate::language(lang)?;
    Some(slot.get_or_init(|| Query::new(&grammar, source).expect("built-in edge cases query")))
}

/// Extract from the same bytes used to produce `symbols` with [`crate::extract_file`].
/// Source order, then kind. No partial results on timeout or syntax errors.
/// Languages without an edge case query yield no cases.
pub fn extract(
    ctx: &mut ThreadCtx<'_>,
    lang: Lang,
    bytes: &[u8],
    symbols: &[Symbol],
) -> Result<Vec<EdgeCase>, ParseProblem> {
    let Some(query) = query(lang) else {
        return Ok(Vec::new());
    };
    let mut outcome = ParseOutput::default();
    let Some((tree, deadline)) = ctx.parse_tree(lang, bytes, &mut outcome) else {
        return Err(crate::problems::outcome_problem(&outcome).unwrap_or(ParseProblem::NoGrammar));
    };
    if let Some(problem) = crate::problems::syntax_errors(&tree, deadline) {
        return Err(problem);
    }

    let mut out = Vec::new();
    let mut scopes: Vec<Scope<'_>> = Vec::new();
    let mut progress = QueryDeadline::new(deadline);
    {
        let mut check = |_: &tree_sitter::QueryCursorState| progress.check();
        let mut captures = ctx.cursor.captures_with_options(
            query,
            tree.root_node(),
            bytes,
            QueryCursorOptions::new().progress_callback(&mut check),
        );
        while let Some((m, i)) = captures.next() {
            if Instant::now() >= deadline {
                return Err(ParseProblem::TimedOut);
            }
            let capture = m.captures()[*i];
            let node = capture.node;
            let role = query.capture_names()[capture.index as usize];
            while scopes.last().is_some_and(|s| s.end <= node.start_byte()) {
                scopes.pop();
            }
            if role == "function" {
                scopes.push(Scope::new(node, symbols));
                continue;
            }
            let Some(scope) = scopes.last() else {
                continue;
            };
            let Some(owner) = scope.owner else { continue };
            let mut emit = |kind, evidence, rejected: Option<Node<'_>>| {
                out.push(EdgeCase {
                    owner,
                    kind,
                    span: span(evidence),
                    rejected: rejected.map(span),
                });
            };
            match role {
                "return" if early(node, scope.body) => emit(Kind::EarlyReturn, node, None),
                "branch" | "test" => {
                    let mut test = node;
                    if role == "branch" {
                        let Some(condition) = node.child_by_field_name("condition") else {
                            continue;
                        };
                        test = unwrapped(condition);
                        let (exits, rejects) = exit_kind(node, bytes);
                        if exits && is_guard(node) {
                            emit(Kind::Guard, test, None);
                        }
                        if rejects {
                            let rejected = conditions::rejected(lang, test, bytes);
                            emit(Kind::Validation, test, rejected);
                        }
                    }
                    conditions::inspect(lang, test, bytes, deadline, |kind, part| {
                        emit(kind, part, None);
                    })?;
                }
                "constant" => {
                    if let Some(kind) = conditions::constant(lang, unwrapped(node), bytes) {
                        emit(kind, node, None);
                    }
                }
                _ => {}
            }
        }
    }
    if progress.timed_out || Instant::now() >= deadline {
        return Err(ParseProblem::TimedOut);
    }
    out.sort_unstable_by_key(|c| (c.span.bytes.0, c.kind, c.span.bytes.1));
    out.dedup();
    if Instant::now() >= deadline {
        return Err(ParseProblem::TimedOut);
    }
    Ok(out)
}

fn span(node: Node<'_>) -> Span {
    let first = node.start_position().row + 1;
    let end = node.end_position();
    let last = end.row + usize::from(end.column != 0);
    Span {
        bytes: (node.start_byte() as u32, node.end_byte() as u32),
        lines: (first as u32, last.max(first) as u32),
    }
}

/// Match the exact definition used by symbols.scm, including Python decorators
/// and JS fields/declarators. Unindexed callbacks still open a scope so their
/// branches and returns never leak into the enclosing function.
struct Scope<'t> {
    end: usize,
    body: Option<Node<'t>>,
    owner: Option<u32>,
}

impl<'t> Scope<'t> {
    fn new(node: Node<'t>, symbols: &[Symbol]) -> Self {
        let definition = node
            .parent()
            .filter(|p| {
                matches!(
                    p.kind(),
                    "decorated_definition"
                        | "variable_declarator"
                        | "field_definition"
                        | "public_field_definition"
                )
            })
            .unwrap_or(node);
        let start = definition.start_byte() as u32;
        let index = symbols.partition_point(|s| s.bytes.0 < start);
        let owner = symbols
            .get(index)
            .filter(|s| {
                s.bytes == (start, definition.end_byte() as u32)
                    && matches!(s.kind, SymbolKind::Method | SymbolKind::Function)
            })
            .map(|_| index as u32);
        Self {
            end: node.end_byte(),
            body: node.child_by_field_name("body"),
            owner,
        }
    }
}

fn early(node: Node<'_>, body: Option<Node<'_>>) -> bool {
    let statement = node
        .parent()
        .filter(|p| p.kind() == "expression_statement")
        .unwrap_or(node);
    if statement.parent() != body {
        return true;
    }
    let mut next = statement.next_named_sibling();
    while let Some(n) = next {
        if !n.is_extra() {
            return true;
        }
        next = n.next_named_sibling();
    }
    false
}

fn is_guard(node: Node<'_>) -> bool {
    node.kind() != "elif_clause"
        && node.child_by_field_name("alternative").is_none()
        && node.parent().is_none_or(|n| n.kind() != "else_clause")
}

fn first(node: Node<'_>) -> Option<Node<'_>> {
    node.named_children(&mut node.walk()).find(|n| !n.is_extra())
}

fn unwrapped(mut node: Node<'_>) -> Node<'_> {
    while matches!(
        node.kind(),
        "parenthesized_expression" | "expression_statement" | "match_pattern" | "case_pattern"
    ) {
        let Some(inner) = first(node) else { break };
        node = inner;
    }
    node
}

/// Only a direct exit counts. With multiple statements an earlier one could
/// bypass the throw, so we cannot claim that the condition rejects a value.
/// A fallback return alone is not evidence of rejection either.
fn exit_kind(branch: Node<'_>, src: &[u8]) -> (bool, bool) {
    let Some(mut exit) = branch.child_by_field_name("consequence") else {
        return (false, false);
    };
    if matches!(exit.kind(), "block" | "statement_block") {
        let mut cursor = exit.walk();
        let mut statements = exit.named_children(&mut cursor).filter(|n| !n.is_extra());
        let Some(only) = statements.next() else {
            return (false, false);
        };
        if statements.next().is_some() {
            return (false, false);
        }
        exit = only;
    }
    exit = unwrapped(exit);
    match exit.kind() {
        "throw_statement" | "raise_statement" => (true, true),
        "return_statement" => (true, false),
        "return_expression" => {
            let rejects = first(exit).map(unwrapped).is_some_and(|value| {
                value.kind() == "call_expression"
                    && value
                        .child_by_field_name("function")
                        .is_some_and(|f| matches!(&src[f.byte_range()], b"Err" | b"Result::Err"))
            });
            (true, rejects)
        }
        _ => (false, false),
    }
}
