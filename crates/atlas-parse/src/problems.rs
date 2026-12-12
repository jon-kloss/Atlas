//! Parse problems of one file (SDD 17.3, 21): what went wrong and where.

use std::time::Instant;

use atlas_core::ProblemKind;
use tree_sitter::{Node, Tree};

use crate::ParseOutput;

/// The most syntax errors counted in one file.
pub const MAX_ERRORS_COUNTED: u32 = 1_000;

/// How many tree nodes [`syntax_errors`] visits between two looks at the clock.
const DEADLINE_STRIDE: u32 = 4_096;

/// Why a file did not parse cleanly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseProblem {
    /// Error or missing nodes, counted up to [`MAX_ERRORS_COUNTED`]; the line
    /// (1-based) is the first one in the file.
    SyntaxErrors {
        count: u32,
        first_line: u32,
    },
    TimedOut,
    TooDeep,
    Unreadable,
    /// Over the parse size limit.
    TooLarge {
        bytes: u64,
    },
    /// A known language without a grammar.
    NoGrammar,
}

impl ParseProblem {
    pub fn kind(&self) -> ProblemKind {
        match self {
            ParseProblem::SyntaxErrors { .. } => ProblemKind::SyntaxErrors,
            ParseProblem::TimedOut => ProblemKind::TimedOut,
            ParseProblem::TooDeep => ProblemKind::TooDeep,
            ParseProblem::Unreadable => ProblemKind::Unreadable,
            ParseProblem::TooLarge { .. } => ProblemKind::TooLarge,
            ParseProblem::NoGrammar => ProblemKind::NoGrammar,
        }
    }

    /// The `ParseErrorCount` and `FirstErrorLine` metric values the store
    /// keeps for this problem.
    pub fn metrics(&self) -> (Option<f64>, Option<f64>) {
        match *self {
            ParseProblem::SyntaxErrors { count, first_line } => {
                (Some(f64::from(count)), Some(f64::from(first_line)))
            }
            p => (p.kind().metric_code(), None),
        }
    }
}

/// The problem a parse outcome shows, other than syntax errors, which need
/// the tree ([`syntax_errors`]).
pub(crate) fn outcome_problem(out: &ParseOutput) -> Option<ParseProblem> {
    if out.timed_out {
        Some(ParseProblem::TimedOut)
    } else if out.too_deep {
        Some(ParseProblem::TooDeep)
    } else if !out.parsed {
        Some(ParseProblem::NoGrammar)
    } else {
        None
    }
}

/// Count the error and missing nodes of `tree` and find the first one's line.
///
/// The walk only enters nodes that contain an error, never enters an error
/// node (one giant error is one error), stops at [`MAX_ERRORS_COUNTED`] and
/// at `deadline`. `None` when the tree has no error.
pub(crate) fn syntax_errors(tree: &Tree, deadline: Instant) -> Option<ParseProblem> {
    let root = tree.root_node();
    if !root.has_error() {
        return None;
    }
    let (mut count, mut first_line, mut steps) = (0u32, None, 0u32);
    let mut cursor = root.walk();
    // The root itself can be the error node.
    let mut node: Node<'_> = root;
    'walk: loop {
        steps += 1;
        if steps % DEADLINE_STRIDE == 0 && Instant::now() >= deadline {
            break;
        }
        let mut descend = false;
        if node.is_error() || node.is_missing() {
            count += 1;
            first_line.get_or_insert(node.start_position().row as u32 + 1);
            if count >= MAX_ERRORS_COUNTED {
                break;
            }
        } else if node.has_error() {
            descend = true;
        }
        if descend && cursor.goto_first_child() {
            node = cursor.node();
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                node = cursor.node();
                continue 'walk;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    let first_line = first_line.unwrap_or_else(|| innermost_error_line(root));
    Some(ParseProblem::SyntaxErrors {
        count: count.max(1),
        first_line,
    })
}

/// The tree has an error but no error or missing node can be reached: the
/// parser inserted a missing token of a hidden rule (Python's newline and
/// indentation tokens, for one), which the node API does not expose. The
/// best line left is where the innermost node that holds the error starts,
/// which can be well above the real one (the first line of the file when
/// the statements are direct children of the root).
fn innermost_error_line(root: Node<'_>) -> u32 {
    let mut node = root;
    'down: loop {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.has_error() {
                node = child;
                continue 'down;
            }
        }
        return node.start_position().row as u32 + 1;
    }
}
