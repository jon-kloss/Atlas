//! The first paragraph of a README (SDD 11.1 "What this is") and its first
//! sentence (a purpose line, story #366). The text is the repository's own,
//! kept as written apart from joining its lines: the briefing shows it as a
//! quote with its path and lines, never as Atlas's claim.

/// Longest quote kept, in bytes; longer paragraphs are cut at a character
/// boundary and marked as cut.
pub const MAX_QUOTE_BYTES: usize = 600;

/// A paragraph found in a text file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    /// 1-based line numbers, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    /// The lines joined with single spaces.
    pub text: String,
}

/// Whether a README file name is one Atlas reads, and its preference (lower
/// is better): `README.md` first, then no extension, `.rst`, `.txt`,
/// `.markdown`; any case.
pub fn readme_rank(name: &[u8]) -> Option<u8> {
    let lower = name.to_ascii_lowercase();
    match lower.as_slice() {
        b"readme.md" => Some(0),
        b"readme" => Some(1),
        b"readme.rst" => Some(2),
        b"readme.txt" => Some(3),
        b"readme.markdown" => Some(4),
        _ => None,
    }
}

fn is_rule(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3
        && (t.bytes().all(|b| b == b'-')
            || t.bytes().all(|b| b == b'=')
            || t.bytes().all(|b| b == b'*')
            || t.bytes().all(|b| b == b'~')
            || t.bytes().all(|b| b == b'_')
            || t.bytes().all(|b| b == b'#'))
}

/// A line that is not prose: a heading, an image or badge, HTML, a table, a
/// list item, a block quote, a directive or a rule.
fn is_noise(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with('#')
        || t.starts_with('<')
        || t.starts_with("![")
        || t.starts_with("[![")
        || t.starts_with('|')
        || t.starts_with('>')
        || t.starts_with("..")
        || t.starts_with(":")
        || t.starts_with("- ")
        || t.starts_with("* ")
        || t.starts_with("+ ")
        || (t.starts_with('[') && t.contains("]:"))
        || is_rule(t)
}

/// The first paragraph of prose: the first run of non-blank lines that are
/// not headings, badges, HTML, fenced code, front matter or lists. A line
/// underlined by `---` or `===` (a setext heading) is a heading. `None`
/// when there is none.
pub fn first_paragraph(text: &str) -> Option<Paragraph> {
    let text = text.trim_start_matches('\u{feff}');
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    // Front matter.
    if lines.first().is_some_and(|l| l.trim() == "---")
        && let Some(end) = lines[1..].iter().position(|l| l.trim() == "---")
    {
        i = end + 2;
    }
    let mut in_fence = false;
    let mut in_html = 0usize;
    while i < lines.len() {
        let line = lines[i];
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            i += 1;
            continue;
        }
        if in_fence {
            i += 1;
            continue;
        }
        // Lines inside an HTML block (a `<p align=...>` header) are skipped
        // until the block closes.
        if t.starts_with('<') && !t.starts_with("</") && !t.ends_with('>') {
            in_html += 1;
        } else if in_html > 0 && t.ends_with('>') {
            in_html -= 1;
            i += 1;
            continue;
        }
        if in_html > 0 || t.is_empty() || is_noise(line) {
            i += 1;
            continue;
        }
        if lines.get(i + 1).is_some_and(|n| is_rule(n)) {
            i += 2;
            continue;
        }
        // Prose starts here; it runs to a blank or a noise line.
        let start = i;
        let mut parts = Vec::new();
        while i < lines.len() {
            let l = lines[i];
            if l.trim().is_empty() || is_noise(l) || l.trim().starts_with("```") {
                break;
            }
            if lines.get(i + 1).is_some_and(|n| is_rule(n)) && i > start {
                break;
            }
            parts.push(l.trim());
            i += 1;
        }
        return Some(Paragraph {
            start_line: start as u32 + 1,
            end_line: i as u32,
            text: parts.join(" "),
        });
    }
    None
}

/// The first sentence of a paragraph: up to and including the first `.`,
/// `!` or `?` that is followed by a space or the end, and is not part of a
/// short abbreviation (`e.g.`, `i.e.`, `etc.`, `vs.`). The whole paragraph
/// when there is no such stop.
pub fn first_sentence(text: &str) -> &str {
    let b = text.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if !matches!(c, b'.' | b'!' | b'?') {
            continue;
        }
        let end = i + 1;
        if end < b.len() && b[end] != b' ' {
            continue;
        }
        if c == b'.' {
            let word_start = text[..i].rfind(' ').map_or(0, |s| s + 1);
            let word = text[word_start..end].to_ascii_lowercase();
            if matches!(word.as_str(), "e.g." | "i.e." | "etc." | "vs." | "approx.") {
                continue;
            }
        }
        return &text[..end];
    }
    text
}

/// `text` cut to at most `max` bytes at a character boundary, and whether
/// it was cut.
pub fn clip(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].trim_end().to_string(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_heading_badges_and_html() {
        let t = "# Tool\n\n[![ci](x)](y) [![v](a)](b)\n\n<p align=\"center\">\n  <img src=\"x\">\n</p>\n\nA fast tool\nfor searching.\n\nMore.\n";
        let p = first_paragraph(t).unwrap();
        assert_eq!(p.text, "A fast tool for searching.");
        assert_eq!((p.start_line, p.end_line), (9, 10));
    }

    #[test]
    fn a_setext_heading_is_not_the_paragraph() {
        let t = "ripgrep (rg)\n------------\nripgrep searches\nrecursively.\n\nNext.";
        let p = first_paragraph(t).unwrap();
        assert_eq!(p.text, "ripgrep searches recursively.");
        assert_eq!((p.start_line, p.end_line), (3, 4));
    }

    #[test]
    fn fences_front_matter_and_lists_are_skipped() {
        let t = "---\ntitle: x\n---\n```\ncode\n```\n- item\n\nProse here.\n";
        let p = first_paragraph(t).unwrap();
        assert_eq!(p.text, "Prose here.");
        assert_eq!(p.start_line, 9);
    }

    #[test]
    fn nothing_but_headings_gives_none() {
        assert_eq!(first_paragraph("# A\n\n## B\n"), None);
        assert_eq!(first_paragraph(""), None);
    }

    #[test]
    fn first_sentence_stops_at_the_first_full_stop() {
        assert_eq!(first_sentence("A tool. It runs."), "A tool.");
        assert_eq!(
            first_sentence("Reads files, e.g. logs. Then more."),
            "Reads files, e.g. logs."
        );
        assert_eq!(first_sentence("Version 1.2 is out"), "Version 1.2 is out");
        assert_eq!(first_sentence("No stop"), "No stop");
    }

    #[test]
    fn clip_respects_character_boundaries() {
        assert_eq!(clip("héllo", 2), ("h".to_string(), true));
        assert_eq!(clip("abc", 3), ("abc".to_string(), false));
    }

    #[test]
    fn readme_names_rank_markdown_first() {
        assert_eq!(readme_rank(b"README.md"), Some(0));
        assert_eq!(readme_rank(b"Readme"), Some(1));
        assert_eq!(readme_rank(b"README.rst"), Some(2));
        assert_eq!(readme_rank(b"READ.md"), None);
    }
}
