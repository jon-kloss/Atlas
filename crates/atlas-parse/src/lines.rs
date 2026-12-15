//! Code lines per file (SDD 4.1 footprint, SDD 9 Size lens): the lines that
//! are neither blank nor only comment.

use std::time::Instant;

use atlas_core::Lang;
use atlas_walk::ContentScan;
use tree_sitter::{Node, Tree};

/// A file over this many lines gets the largest footprint bucket and a
/// "very large" badge (SDD 21); its symbols are still indexed.
pub const VERY_LARGE_LINES: u32 = 50_000;

/// Line counts of one file. `total == blank + comment + code`.
///
/// Lines end at `\n`; an unterminated last line counts; `\r` and other ASCII
/// whitespace do not make a line non-blank (the walk's scan, SDD 18.2, uses
/// the same rule, so `total` equals its `total_lines`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineCounts {
    pub total: u32,
    /// Lines of ASCII whitespace only.
    pub blank: u32,
    /// Lines whose only non-whitespace bytes are inside comments.
    pub comment: u32,
    /// Lines with a non-whitespace byte outside every comment.
    pub code: u32,
}

impl LineCounts {
    /// Over [`VERY_LARGE_LINES`] lines in total.
    pub fn very_large(&self) -> bool {
        self.total > VERY_LARGE_LINES
    }
}

/// Node kinds that are comments in `lang`'s grammar. Rust doc comments are
/// `line_comment` or `block_comment` nodes too; Python docstrings are
/// strings, so they count as code (decision 0028 assumption). An `ERROR`
/// node is never a comment.
pub(crate) fn comment_kinds(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => &["line_comment", "block_comment"],
        Lang::Python | Lang::C => &["comment"],
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => &["comment", "html_comment"],
        _ => &[],
    }
}

/// Counts for a file that was not parsed (no grammar, too large, too deep,
/// timed out): comments cannot be told apart, so `code` is the non-blank
/// line count.
pub fn count_lines_unparsed(scan: &ContentScan) -> LineCounts {
    LineCounts {
        total: scan.total_lines,
        blank: scan.total_lines.saturating_sub(scan.non_blank_lines),
        comment: 0,
        code: scan.non_blank_lines,
    }
}

/// Same as [`count_lines_unparsed`], from the bytes (for a file the walk
/// did not scan).
pub fn count_lines_plain(bytes: &[u8]) -> LineCounts {
    count_with(bytes, &[])
}

/// Counts for a parsed file. `comment_kind_ids` are the grammar's node kind
/// ids of comments.
pub fn count_lines(tree: &Tree, bytes: &[u8], comment_kind_ids: &[u16]) -> LineCounts {
    let mut ranges = Vec::new();
    collect_comments(tree.root_node(), comment_kind_ids, None, &mut ranges);
    count_with(bytes, &ranges)
}

/// [`count_lines`] under a file's deadline: `None` when the walk for
/// comments runs past it (#553).
pub(crate) fn count_lines_until(
    tree: &Tree,
    bytes: &[u8],
    comment_kind_ids: &[u16],
    deadline: Instant,
) -> Option<LineCounts> {
    let mut ranges = Vec::new();
    collect_comments(
        tree.root_node(),
        comment_kind_ids,
        Some(deadline),
        &mut ranges,
    )
    .then(|| count_with(bytes, &ranges))
}

/// How many nodes [`collect_comments`] visits between two looks at the clock.
const DEADLINE_STRIDE: u32 = 4_096;

/// Byte ranges of comment nodes in source order, not overlapping (a comment
/// node's children are not visited). False when `deadline` passed first.
fn collect_comments(
    root: Node<'_>,
    ids: &[u16],
    deadline: Option<Instant>,
    out: &mut Vec<(usize, usize)>,
) -> bool {
    if ids.is_empty() {
        return true;
    }
    let mut cur = root.walk();
    let mut steps = 0u32;
    'walk: loop {
        steps = steps.wrapping_add(1);
        if steps.is_multiple_of(DEADLINE_STRIDE) && deadline.is_some_and(|d| Instant::now() >= d) {
            return false;
        }
        let n = cur.node();
        if ids.contains(&n.kind_id()) && !n.is_error() {
            out.push((n.start_byte(), n.end_byte()));
        } else if cur.goto_first_child() {
            continue;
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
    true
}

fn is_ws(b: &u8) -> bool {
    b.is_ascii_whitespace()
}

/// One pass over `bytes` with `comments` sorted by start and disjoint.
fn count_with(bytes: &[u8], comments: &[(usize, usize)]) -> LineCounts {
    let mut c = LineCounts::default();
    let mut ci = 0;
    let mut start = 0;
    while start < bytes.len() {
        let end = bytes[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| start + i);
        let (mut code, mut comment) = (false, false);
        let mut p = start;
        while p < end && !code {
            while ci < comments.len() && comments[ci].1 <= p {
                ci += 1;
            }
            match comments.get(ci) {
                Some(&(s, e)) if s <= p => {
                    let stop = e.min(end);
                    comment |= !bytes[p..stop].iter().all(is_ws);
                    p = stop;
                }
                next => {
                    let stop = next.map_or(end, |&(s, _)| s.min(end));
                    code = !bytes[p..stop].iter().all(is_ws);
                    p = stop;
                }
            }
        }
        c.total += 1;
        if code {
            c.code += 1;
        } else if comment {
            c.comment += 1;
        } else {
            c.blank += 1;
        }
        start = end + 1;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> (u32, u32, u32, u32) {
        let c = count_lines_plain(s.as_bytes());
        (c.total, c.blank, c.comment, c.code)
    }

    #[test]
    fn plain_counts() {
        assert_eq!(plain(""), (0, 0, 0, 0));
        assert_eq!(plain("a"), (1, 0, 0, 1));
        assert_eq!(plain("a\n"), (1, 0, 0, 1));
        assert_eq!(plain("a\n\n \t\r\nb"), (4, 2, 0, 2));
        assert_eq!(plain("\n"), (1, 1, 0, 0));
    }

    #[test]
    fn ranges_split_a_line() {
        // "ab /* c */\n  /* d\n\n e */ f\n"
        let src = b"ab /* c */\n  /* d\n\n e */ f\n";
        let ranges = [(3, 10), (13, 24)];
        let c = count_with(src, &ranges);
        assert_eq!((c.total, c.blank, c.comment, c.code), (4, 1, 1, 2));
    }
}
