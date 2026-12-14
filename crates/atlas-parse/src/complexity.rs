//! Cyclomatic complexity (SDD 9, Complexity and Hotspots lenses), counted in
//! one pass over the parse tree.
//!
//! A function's complexity is 1 plus its decision points. The SDD does not
//! say which nodes count; Atlas counts, per language:
//!
//! - every `if` (and Python `elif`), `while`, `for` (including `for in`,
//!   `for of` and Rust `loop`), and `do while`;
//! - every `match` or `switch` arm after the first (`case`, `default`;
//!   Python `case`);
//! - every `catch` or `except` clause;
//! - every conditional expression (`a ? b : c`, Python `b if a else c`);
//! - every short-circuit operator: `&&`, `||`, `??` and their assignment
//!   forms in Rust and the JavaScript family, `and` and `or` in Python;
//! - Python comprehension clauses (`for` and `if` inside `[...]`, `{...}`,
//!   `(...)`).
//!
//! Not counted: anything inside a Rust macro invocation (tree-sitter reads
//! its arguments as a token tree, so `assert!(a && b)` adds nothing), `?` (Rust try), `?.`, `else`, `try`, `finally`, `break`,
//! `continue`, `return`, `await`, `assert`, `with`, and the arms of a
//! `match` or `switch` that has only one.
//!
//! A decision point belongs to the innermost enclosing *function symbol*
//! (a [`SymbolKind::Function`] or [`SymbolKind::Method`] the extractor
//! found). Closures and lambdas are not symbols, so their points count for
//! the function around them; a nested function symbol keeps its own. The
//! decision points outside every function (module-level code, class bodies)
//! count for the file only. The file's complexity is the sum of its
//! functions' complexities plus those outside points; a file without
//! functions or decisions has 0.

use std::sync::OnceLock;
use std::time::Instant;

use atlas_core::{Lang, SymbolKind};
use tree_sitter::{Language, Node, TreeCursor};

use crate::Symbol;
use crate::lang::language;

/// Nodes visited between two looks at the clock.
const DEADLINE_STRIDE: u32 = 8_192;

/// What a node kind does to the count.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    None,
    /// One decision point.
    One,
    /// One decision point, unless it is the first of its siblings of this
    /// class (a `match` or `switch` arm).
    Arm,
    /// A short-circuit operator token: one decision point when its parent is
    /// an expression of the kinds in [`Table::op_parents`].
    Operator,
}

/// Node kinds by language, by name; `Operator` entries are anonymous tokens.
struct Names {
    one: &'static [&'static str],
    arm: &'static [&'static str],
    operators: &'static [&'static str],
    op_parents: &'static [&'static str],
    comments: &'static [&'static str],
}

const RUST: Names = Names {
    one: &[
        "if_expression",
        "while_expression",
        "loop_expression",
        "for_expression",
    ],
    arm: &["match_arm"],
    operators: &["&&", "||"],
    op_parents: &["binary_expression", "let_chain"],
    comments: &["line_comment", "block_comment"],
};

const JS_FAMILY: Names = Names {
    one: &[
        "if_statement",
        "while_statement",
        "do_statement",
        "for_statement",
        "for_in_statement",
        "catch_clause",
        "ternary_expression",
    ],
    arm: &["switch_case", "switch_default"],
    operators: &["&&", "||", "??", "&&=", "||=", "??="],
    op_parents: &["binary_expression", "augmented_assignment_expression"],
    comments: &["comment"],
};

const PYTHON: Names = Names {
    one: &[
        "if_statement",
        "elif_clause",
        "while_statement",
        "for_statement",
        "except_clause",
        "conditional_expression",
        "for_in_clause",
        "if_clause",
    ],
    arm: &["case_clause"],
    operators: &["and", "or"],
    op_parents: &["boolean_operator"],
    comments: &["comment"],
};

/// Kind ids of one grammar, by class.
struct Table {
    class: Vec<Class>,
    op_parent: Vec<bool>,
    comment: Vec<bool>,
}

fn names(lang: Lang) -> Option<&'static Names> {
    match lang {
        Lang::Rust => Some(&RUST),
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => Some(&JS_FAMILY),
        Lang::Python => Some(&PYTHON),
        _ => None,
    }
}

impl Table {
    fn build(names: &Names, grammar: &Language) -> Table {
        let n = grammar.node_kind_count();
        let mut t = Table {
            class: vec![Class::None; n],
            op_parent: vec![false; n],
            comment: vec![false; n],
        };
        let mut set = |kinds: &[&str], named: bool, f: &mut dyn FnMut(&mut Table, usize)| {
            for k in kinds {
                let id = usize::from(grammar.id_for_node_kind(k, named));
                // A name the grammar lacks is id 0; the test below keeps
                // that from going unnoticed.
                if id != 0 && id < n {
                    f(&mut t, id);
                }
            }
        };
        set(names.one, true, &mut |t, i| t.class[i] = Class::One);
        set(names.arm, true, &mut |t, i| t.class[i] = Class::Arm);
        set(names.operators, false, &mut |t, i| {
            t.class[i] = Class::Operator;
        });
        set(names.op_parents, true, &mut |t, i| t.op_parent[i] = true);
        set(names.comments, true, &mut |t, i| t.comment[i] = true);
        t
    }
}

fn table(lang: Lang) -> Option<&'static Table> {
    static TABLES: [OnceLock<Table>; 11] = [const { OnceLock::new() }; 11];
    let names = names(lang)?;
    let grammar = language(lang)?;
    Some(TABLES[usize::from(lang.value())].get_or_init(|| Table::build(names, &grammar)))
}

/// Whether complexity is measured for `lang`.
pub fn measured(lang: Lang) -> bool {
    names(lang).is_some()
}

/// What [`measure`] found.
pub(crate) struct Measured {
    /// Per symbol, in the order given: 1 plus decision points for a function
    /// or method, 0 for any other symbol.
    pub(crate) symbols: Vec<u32>,
    /// The file's complexity (see the module docs).
    pub(crate) file: u32,
}

fn is_function(s: &Symbol) -> bool {
    matches!(s.kind, SymbolKind::Function | SymbolKind::Method)
}

/// Count the decision points under `root`, `None` when `lang` is not
/// measured or `deadline` passed. `symbols` are in source order, outer
/// before inner, and their byte ranges are those of tree nodes.
pub(crate) fn measure(
    lang: Lang,
    root: Node<'_>,
    symbols: &[Symbol],
    deadline: Instant,
) -> Option<Option<Measured>> {
    let Some(t) = table(lang) else {
        return Some(None);
    };
    let mut counts = vec![0u32; symbols.len()];
    let mut outside = 0u32;
    // Function symbols in source order, with their byte ranges.
    let fns: Vec<(u32, u32, usize)> = symbols
        .iter()
        .enumerate()
        .filter(|(_, s)| is_function(s))
        .map(|(i, s)| (s.bytes.0, s.bytes.1, i))
        .collect();
    let mut next = 0usize;
    // The functions the walk is inside: (end byte, symbol index).
    let mut open: Vec<(u32, usize)> = Vec::new();
    let mut cursor: TreeCursor<'_> = root.walk();
    let mut visited = 0u32;
    'walk: loop {
        let node = cursor.node();
        visited += 1;
        if visited.is_multiple_of(DEADLINE_STRIDE) && Instant::now() >= deadline {
            return None;
        }
        let (start, end) = (node.start_byte() as u32, node.end_byte() as u32);
        while open.last().is_some_and(|o| o.0 <= start) {
            open.pop();
        }
        while next < fns.len() && fns[next].0 < start {
            next += 1;
        }
        if next < fns.len() && fns[next].0 == start && fns[next].1 == end {
            let i = fns[next].2;
            counts[i] = 1;
            open.push((end, i));
            next += 1;
        }
        let kind = usize::from(node.kind_id());
        let counted = match t.class.get(kind).copied().unwrap_or(Class::None) {
            Class::None => false,
            Class::One => true,
            Class::Arm => has_earlier_arm(node, t),
            Class::Operator => node
                .parent()
                .is_some_and(|p| t.op_parent.get(usize::from(p.kind_id())) == Some(&true)),
        };
        if counted {
            match open.last() {
                Some(&(_, i)) => counts[i] += 1,
                None => outside += 1,
            }
        }
        if cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                break 'walk;
            }
        }
    }
    let file = counts.iter().sum::<u32>().saturating_add(outside);
    Some(Some(Measured {
        symbols: counts,
        file,
    }))
}

/// Whether an arm sits after another arm among its siblings (comments
/// skipped).
fn has_earlier_arm(node: Node<'_>, t: &Table) -> bool {
    let mut prev = node.prev_named_sibling();
    while let Some(p) = prev {
        let k = usize::from(p.kind_id());
        if t.class.get(k) == Some(&Class::Arm) {
            return true;
        }
        if !t.comment.get(k).copied().unwrap_or(false) {
            return false;
        }
        prev = p.prev_named_sibling();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A typo in a node name would silently count nothing: every listed
    /// kind must exist in its grammar.
    #[test]
    fn every_listed_kind_exists_in_its_grammar() {
        for lang in [
            Lang::Rust,
            Lang::JavaScript,
            Lang::TypeScript,
            Lang::Tsx,
            Lang::Python,
        ] {
            let n = names(lang).unwrap();
            let g = language(lang).unwrap();
            let lists = [
                (n.one, true),
                (n.arm, true),
                (n.operators, false),
                (n.op_parents, true),
                (n.comments, true),
            ];
            for (kinds, named) in lists {
                for k in kinds {
                    assert_ne!(g.id_for_node_kind(k, named), 0, "{lang:?}: {k}");
                }
            }
        }
    }
}
