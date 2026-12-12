//! Syntax highlight spans from the tree-sitter grammars that build the map
//! (SDD 13.1, 18.8, story #140).
//!
//! The code panel receives [`Span`]s in **editor offsets**: UTF-16 code units
//! counted from the start of the text, where the text is exactly what the
//! editor holds (CodeMirror 6 measures positions the same way). A character
//! outside the Basic Multilingual Plane (an emoji) is two units and four
//! UTF-8 bytes. This function takes the text as given; which line endings the
//! editor holds is defined by the file-reading command (#142).
//!
//! Spans are sorted, never overlap, carry the innermost class where
//! highlights nest, and adjacent spans of one class are merged. Spans never start
//! or end in whitespace, and whitespace-only spans are dropped.

use std::cell::RefCell;
use std::sync::atomic::AtomicUsize;

use atlas_core::Lang;
use tree_sitter_highlight::{
    Highlight, HighlightConfiguration, HighlightEvent, Highlighter as TsHighlighter,
};

use crate::{MAX_NESTING, language, max_nesting};

/// Texts over this many bytes are not highlighted. Spans arrive in a separate,
/// cancellable request, so a large file's text is never held up by them.
pub const MAX_BYTES: usize = 1_000_000;
/// Texts over this many lines are not highlighted.
pub const MAX_LINES: usize = 20_000;

/// What a span is. The numbers are the wire values (`class` byte of a spans
/// frame) and index [`CLASS_NAMES`]; never reorder, only append.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum HighlightClass {
    Keyword = 0,
    String = 1,
    Comment = 2,
    Function = 3,
    Type = 4,
    Variable = 5,
    Constant = 6,
    Number = 7,
    Operator = 8,
    Punctuation = 9,
    Property = 10,
    Attribute = 11,
    Tag = 12,
    Module = 13,
    Label = 14,
    Escape = 15,
}

/// Names of the classes by wire value, shared with the web layer through the
/// frame metadata.
pub const CLASS_NAMES: [&str; 16] = [
    "keyword",
    "string",
    "comment",
    "function",
    "type",
    "variable",
    "constant",
    "number",
    "operator",
    "punctuation",
    "property",
    "attribute",
    "tag",
    "module",
    "label",
    "escape",
];

impl HighlightClass {
    pub fn name(self) -> &'static str {
        CLASS_NAMES[self as usize]
    }
}

/// Capture-name prefixes the grammars use, with the class each maps to.
/// `tree-sitter-highlight` picks, for a capture such as `function.method`, the
/// recognised name with the most matching dotted parts, so `function.method`
/// falls back to `function` and `punctuation.bracket` to `punctuation`.
const RECOGNIZED: &[(&str, HighlightClass)] = &[
    ("keyword", HighlightClass::Keyword),
    ("string", HighlightClass::String),
    ("comment", HighlightClass::Comment),
    ("function", HighlightClass::Function),
    ("type", HighlightClass::Type),
    ("constructor", HighlightClass::Type),
    ("variable", HighlightClass::Variable),
    ("constant", HighlightClass::Constant),
    ("number", HighlightClass::Number),
    ("operator", HighlightClass::Operator),
    ("punctuation", HighlightClass::Punctuation),
    ("delimiter", HighlightClass::Punctuation),
    ("property", HighlightClass::Property),
    ("attribute", HighlightClass::Attribute),
    ("tag", HighlightClass::Tag),
    ("module", HighlightClass::Module),
    ("label", HighlightClass::Label),
    ("escape", HighlightClass::Escape),
];

/// One highlighted range, in editor offsets (UTF-16 units), `start < end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub class: HighlightClass,
}

/// The result of one request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Highlighted {
    pub spans: Vec<Span>,
    /// Why there are no spans although none were asked to be skipped by the
    /// language: over a limit, too deeply nested, cancelled. `None` for a
    /// normal result, and also for a language without a grammar.
    pub skipped: Option<String>,
}

impl Highlighted {
    fn skipped(reason: impl Into<String>) -> Self {
        Highlighted {
            spans: Vec::new(),
            skipped: Some(reason.into()),
        }
    }
}

/// One configuration per language, each built on first use (a build compiles
/// the queries and costs milliseconds, so never per request).
static CONFIGS: [std::sync::OnceLock<HighlightConfiguration>; 6] =
    [const { std::sync::OnceLock::new() }; 6];

const SUPPORTED: [Lang; 6] = [
    Lang::C,
    Lang::Rust,
    Lang::Python,
    Lang::JavaScript,
    Lang::TypeScript,
    Lang::Tsx,
];

/// The highlight configuration of a language. `None` for a language without
/// a grammar.
fn config(lang: Lang) -> Option<&'static HighlightConfiguration> {
    let i = SUPPORTED.iter().position(|l| *l == lang)?;
    Some(CONFIGS[i].get_or_init(|| build_config(lang).expect("built-in highlight query compiles")))
}

/// Compiles one language's queries. Costs milliseconds: called once per
/// language, never per request.
fn build_config(lang: Lang) -> Result<HighlightConfiguration, tree_sitter::QueryError> {
    use tree_sitter_javascript as js;
    use tree_sitter_typescript as ts;
    let (highlights, locals) = match lang {
        Lang::C => (tree_sitter_c::HIGHLIGHT_QUERY.to_owned(), String::new()),
        Lang::Rust => (tree_sitter_rust::HIGHLIGHTS_QUERY.to_owned(), String::new()),
        Lang::Python => (
            tree_sitter_python::HIGHLIGHTS_QUERY.to_owned(),
            String::new(),
        ),
        // The JavaScript grammar parses JSX, so its tags need the JSX query.
        Lang::JavaScript => (
            format!("{}\n{}", js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY),
            js::LOCALS_QUERY.to_owned(),
        ),
        // The TypeScript query extends JavaScript's, so both are used.
        Lang::TypeScript => (
            format!("{}\n{}", js::HIGHLIGHT_QUERY, ts::HIGHLIGHTS_QUERY),
            format!("{}\n{}", js::LOCALS_QUERY, ts::LOCALS_QUERY),
        ),
        Lang::Tsx => (
            format!(
                "{}\n{}\n{}",
                js::HIGHLIGHT_QUERY,
                js::JSX_HIGHLIGHT_QUERY,
                ts::HIGHLIGHTS_QUERY
            ),
            format!("{}\n{}", js::LOCALS_QUERY, ts::LOCALS_QUERY),
        ),
        _ => unreachable!("only languages with a grammar are configured"),
    };
    let grammar = language(lang).expect("language has a grammar");
    let mut cfg =
        HighlightConfiguration::new(grammar, format!("{lang:?}"), &highlights, "", &locals)?;
    let names: Vec<&str> = RECOGNIZED.iter().map(|(n, _)| *n).collect();
    cfg.configure(&names);
    Ok(cfg)
}

thread_local! {
    /// One highlighter per thread: it owns a parser worth reusing.
    static HIGHLIGHTER: RefCell<TsHighlighter> = RefCell::new(TsHighlighter::new());
}

/// Whether `lang` has a highlight grammar.
pub fn supports(lang: Lang) -> bool {
    config(lang).is_some()
}

/// Highlights `text`. `cancel` is checked while highlighting: set it to a
/// non-zero value from another thread to stop (the result is `skipped`).
///
/// A language without a grammar returns no spans and no reason.
pub fn highlight(lang: Lang, text: &str, cancel: Option<&AtomicUsize>) -> Highlighted {
    let Some(cfg) = config(lang) else {
        return Highlighted::default();
    };
    if text.len() > MAX_BYTES {
        return Highlighted::skipped(format!("file is over {MAX_BYTES} bytes"));
    }
    if text.bytes().filter(|&b| b == b'\n').count() >= MAX_LINES {
        return Highlighted::skipped(format!("file is over {MAX_LINES} lines"));
    }
    if max_nesting(text.as_bytes()) > MAX_NESTING {
        return Highlighted::skipped("brackets are nested too deeply");
    }
    HIGHLIGHTER.with(|h| {
        let mut h = h.borrow_mut();
        let events = match h.highlight(cfg, text.as_bytes(), None, cancel, |_| None) {
            Ok(e) => e,
            Err(e) => return Highlighted::skipped(e.to_string()),
        };
        match flatten(text, events) {
            Ok(spans) => Highlighted {
                spans,
                skipped: None,
            },
            Err(e) => Highlighted::skipped(e.to_string()),
        }
    })
}

/// Turns highlight events into sorted, merged spans in UTF-16 offsets.
fn flatten(
    text: &str,
    events: impl Iterator<Item = Result<HighlightEvent, tree_sitter_highlight::Error>>,
) -> Result<Vec<Span>, tree_sitter_highlight::Error> {
    let mut spans: Vec<Span> = Vec::new();
    let mut stack: Vec<HighlightClass> = Vec::new();
    // Byte offset and UTF-16 offset of the last position converted; events
    // arrive in increasing order, so one pass over the text is enough.
    let (mut byte, mut unit) = (0usize, 0u32);
    let mut to_units = |target: usize| -> u32 {
        if target > byte {
            unit += text[byte..target].encode_utf16().count() as u32;
            byte = target;
        }
        unit
    };
    for event in events {
        match event? {
            HighlightEvent::HighlightStart(Highlight(i)) => stack.push(RECOGNIZED[i].1),
            HighlightEvent::HighlightEnd => {
                stack.pop();
            }
            HighlightEvent::Source { start, end } => {
                let Some(&class) = stack.last() else { continue };
                if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                    continue;
                }
                // A span never starts or ends in whitespace (a line comment
                // node includes its newline); all-whitespace spans vanish.
                let piece = &text[start..end];
                let lead = piece.len() - piece.trim_start().len();
                let (start, end) = (start + lead, start + lead + piece.trim().len());
                if start >= end {
                    continue;
                }
                let (s, e) = (to_units(start), to_units(end));
                match spans.last_mut() {
                    Some(prev) if prev.class == class && prev.end == s => prev.end = e,
                    _ => spans.push(Span {
                        start: s,
                        end: e,
                        class,
                    }),
                }
            }
        }
    }
    Ok(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Lang; 6] = [
        Lang::C,
        Lang::Rust,
        Lang::Python,
        Lang::JavaScript,
        Lang::TypeScript,
        Lang::Tsx,
    ];

    /// `(text of span, class)` pairs, in editor offsets read back from `text`.
    fn words(lang: Lang, text: &str) -> Vec<(String, HighlightClass)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        highlight(lang, text, None)
            .spans
            .iter()
            .map(|s| {
                (
                    String::from_utf16(&units[s.start as usize..s.end as usize]).unwrap(),
                    s.class,
                )
            })
            .collect()
    }

    fn has(w: &[(String, HighlightClass)], t: &str, c: HighlightClass) -> bool {
        w.iter().any(|(x, k)| x == t && *k == c)
    }

    #[test]
    fn every_configuration_builds() {
        for lang in ALL {
            build_config(lang).unwrap_or_else(|e| panic!("{lang:?}: {e}"));
            assert!(supports(lang));
        }
        assert!(!supports(Lang::Other));
    }

    #[test]
    fn class_names_match_enum() {
        for (_, c) in RECOGNIZED {
            assert_eq!(CLASS_NAMES[*c as usize], c.name());
        }
        assert_eq!(HighlightClass::Escape as usize, CLASS_NAMES.len() - 1);
    }

    #[test]
    fn rust_basics() {
        let w = words(
            Lang::Rust,
            "// hi\nfn main() { let s = \"x\"; }\nstruct P;\n",
        );
        assert!(has(&w, "// hi", HighlightClass::Comment));
        assert!(has(&w, "fn", HighlightClass::Keyword));
        assert!(has(&w, "main", HighlightClass::Function));
        assert!(has(&w, "\"x\"", HighlightClass::String));
        assert!(has(&w, "P", HighlightClass::Type));
    }

    #[test]
    fn python_basics() {
        let w = words(
            Lang::Python,
            "# c\ndef f(x):\n    return 'a'\nclass K: pass\n",
        );
        assert!(has(&w, "# c", HighlightClass::Comment));
        assert!(has(&w, "def", HighlightClass::Keyword));
        assert!(has(&w, "f", HighlightClass::Function));
        assert!(has(&w, "'a'", HighlightClass::String));
    }

    #[test]
    fn typescript_uses_both_queries() {
        let w = words(
            Lang::TypeScript,
            "interface A { n: number }\nfunction g(a: A): string { return `t`; }\n",
        );
        assert!(has(&w, "interface", HighlightClass::Keyword));
        assert!(has(&w, "function", HighlightClass::Keyword));
        assert!(has(&w, "g", HighlightClass::Function));
        assert!(has(&w, "number", HighlightClass::Type));
    }

    #[test]
    fn tsx_and_jsx_mark_tags() {
        for lang in [Lang::Tsx, Lang::JavaScript] {
            let w = words(lang, "const e = <div className=\"a\">hi</div>;\n");
            assert!(has(&w, "div", HighlightClass::Tag), "{lang:?}: {w:?}");
        }
    }

    #[test]
    fn c_basics() {
        let w = words(Lang::C, "int main(void) { return 0; }\n");
        assert!(has(&w, "return", HighlightClass::Keyword));
        assert!(has(&w, "0", HighlightClass::Number));
    }

    #[test]
    fn offsets_are_utf16_with_non_bmp_and_non_ascii() {
        // 'é' is 2 bytes, 1 unit; the emoji is 4 bytes, 2 units.
        let text = "let a = \"é😀\"; // 😀 end\nfn";
        let r = highlight(Lang::JavaScript, text, None);
        let units: Vec<u16> = text.encode_utf16().collect();
        let s = r
            .spans
            .iter()
            .find(|s| s.class == HighlightClass::String)
            .unwrap();
        assert_eq!(s.start, 8);
        assert_eq!(s.end, 8 + 5); // quote, é, emoji (2 units), quote
        assert_eq!(
            String::from_utf16(&units[s.start as usize..s.end as usize]).unwrap(),
            "\"é😀\""
        );
        let c = r
            .spans
            .iter()
            .find(|s| s.class == HighlightClass::Comment)
            .unwrap();
        assert_eq!(
            String::from_utf16(&units[c.start as usize..c.end as usize]).unwrap(),
            "// 😀 end"
        );
    }

    #[test]
    fn spans_are_sorted_disjoint_and_merged() {
        let text = include_str!("highlight.rs");
        let spans = highlight(Lang::Rust, text, None).spans;
        assert!(spans.len() > 1000);
        for s in &spans {
            assert!(s.start < s.end);
        }
        for p in spans.windows(2) {
            assert!(p[0].end <= p[1].start, "{p:?}");
            assert!(
                !(p[0].end == p[1].start && p[0].class == p[1].class),
                "unmerged {p:?}"
            );
        }
        assert!(spans.last().unwrap().end as usize <= text.encode_utf16().count());
    }

    #[test]
    fn no_grammar_or_empty_text_gives_nothing() {
        assert_eq!(
            highlight(Lang::Go, "package x", None),
            Highlighted::default()
        );
        assert_eq!(highlight(Lang::Rust, "", None), Highlighted::default());
    }

    #[test]
    fn limits_skip_with_a_reason() {
        let big = "a".repeat(MAX_BYTES + 1);
        let r = highlight(Lang::Rust, &big, None);
        assert!(r.spans.is_empty() && r.skipped.is_some());
        let lines = "x\n".repeat(MAX_LINES);
        let r = highlight(Lang::Rust, &lines, None);
        assert!(r.spans.is_empty() && r.skipped.is_some());
        let deep = "{".repeat(MAX_NESTING + 1);
        let r = highlight(Lang::JavaScript, &deep, None);
        assert!(r.spans.is_empty() && r.skipped.is_some());
    }

    #[test]
    fn cancellation_stops_highlighting() {
        let cancel = AtomicUsize::new(1);
        let text = "fn a() {}\n".repeat(5000);
        let r = highlight(Lang::Rust, &text, Some(&cancel));
        assert!(r.spans.is_empty());
        assert!(r.skipped.is_some());
    }

    #[test]
    fn invalid_syntax_does_not_panic() {
        for lang in ALL {
            let _ = highlight(lang, "}}} ((( \"unterminated /* <div", None);
        }
    }

    #[test]
    fn one_megabyte_typescript_is_fast_enough() {
        let unit = "export function f(a: number): string { const s = \"x\"; return s + a; } // c\n";
        let mut text = String::new();
        while text.len() + unit.len() <= MAX_BYTES {
            text.push_str(unit);
        }
        highlight(Lang::TypeScript, "let a = 1;", None); // build the configuration first
        let t = std::time::Instant::now();
        let r = highlight(Lang::TypeScript, &text, None);
        let ms = t.elapsed().as_millis();
        eprintln!("{} bytes, {} spans, {ms} ms", text.len(), r.spans.len());
        assert!(r.skipped.is_none() && !r.spans.is_empty());
        // Loose smoke threshold (catches only a blow-up), release builds only.
        if !cfg!(debug_assertions) {
            assert!(ms < 1500, "{ms} ms");
        }
    }
}
