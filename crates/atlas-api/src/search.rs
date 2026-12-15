//! Search commands (SDD 10, story #424): names on every keystroke, full
//! text and topics after a pause.
//!
//! - `search_names` matches part of a file or symbol name, fuzzy, ranked by
//!   reach (`atlas_graph::search`). It is the keystroke path: first results
//!   within 30 ms (SDD 19).
//! - `search_text` is a ranked full-text query over identifiers, comments
//!   and strings (`atlas_index::text`); each hit carries up to
//!   [`MAX_TEXT_LINES`] of its lines.
//! - `search_topic` finds the files about a topic or a plain word, grouped
//!   Strong, Likely and Mentioned, each with the reasons it matched
//!   (decision 0038).
//!
//! **Pause and stale answers.** Text and topic queries wait
//! [`SEARCH_PAUSE_MS`] before they start (open point J of the M2 interface
//! plan): the page may send one per keystroke. Each kind of search has its
//! own lane: a newer request of the same kind stops an older one, which
//! answers with `cancelled` set and no hits. A cancelled answer is not an
//! error; the page drops it.
//!
//! **Size.** Every answer stays under the JSON rule of this crate (200 rows,
//! 8 KB): hits are capped by count and by [`MAX_ANSWER_BYTES`] of
//! repository text; past either, `truncated` is set.
//!
//! **Offsets.** Match positions are UTF-16 code units in the string they
//! refer to, the unit JavaScript strings use.
//!
//! Repository text (names, paths, lines, reasons) is data: insert it as
//! text, never as HTML (SDD 20).

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiError, NodeId, NodeKind};

/// The pause before a text or topic query starts, ms.
pub const SEARCH_PAUSE_MS: u32 = 150;

/// Most name hits per answer.
pub const MAX_NAME_HITS: u32 = 50;
/// Most text hits per answer.
pub const MAX_TEXT_HITS: u32 = 50;
/// Most topic matches per answer.
pub const MAX_TOPIC_HITS: u32 = 100;
/// Name and text matches are counted up to this many; topic matches are
/// counted in full.
pub const MAX_COUNTED: u32 = 200;
/// Lines shown per text hit at most.
pub const MAX_TEXT_LINES: usize = 3;
/// Characters kept of a line shown with a text hit or a reason.
pub const MAX_LINE_CHARS: usize = 160;
/// Reasons sent per topic match at most; the rest are counted.
pub const MAX_REASONS: usize = 3;
/// Bytes of repository text one answer carries at most, counted roughly
/// as the JSON it becomes. Hits past it are left out and the answer is
/// `truncated`.
pub const MAX_ANSWER_BYTES: usize = 7 * 1024;

/// Which text of an entry a name hit matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum NameField {
    /// The file name or the symbol's short name.
    Name,
    /// The file's path (a query with a `/`).
    Path,
    /// The symbol's qualified name (a query with `::` or `.`).
    Qualified,
}

/// How well a name hit matched, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MatchTier {
    Exact,
    Prefix,
    /// Every letter of the query starts a word of the name, or follows one.
    WordStart,
    Other,
}

/// One file or symbol found by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NameHit {
    pub id: NodeId,
    /// `file` or `symbol`.
    pub kind: NodeKind,
    /// The text that matched (see `field`). Repository text.
    pub text: String,
    pub field: NameField,
    pub tier: MatchTier,
    /// UTF-16 offsets in `text` of the matched characters, ascending.
    pub matched: Vec<u32>,
    /// The file's path, for a symbol the path of its file; `None` when
    /// the index does not know it.
    pub path: Option<String>,
    /// The file's reach (0 until links are measured); a symbol has its
    /// file's.
    pub rank: f32,
}

/// The answer to `search_names`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NameAnswer {
    /// The query as received.
    pub query: String,
    pub hits: Vec<NameHit>,
    /// A newer `search_names` request stopped this one: no hits.
    pub cancelled: bool,
    /// More hits were found than sent.
    pub truncated: bool,
    /// Matches found, the sent hits included, counted up to
    /// [`MAX_COUNTED`]; `total - hits.len()` is how many more there are.
    pub total: u32,
    /// There may be more matches than `total` (the count stopped at
    /// [`MAX_COUNTED`], or a phrase was not checked past it).
    pub total_capped: bool,
    /// Time spent searching, ms.
    pub ms: f32,
}

/// A line of a file shown with a hit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HitLine {
    /// 1-based.
    pub line: u32,
    /// The line, trimmed, at most [`MAX_LINE_CHARS`] characters (an
    /// ellipsis marks a cut). Repository text.
    pub text: String,
}

/// Which kind of text a text hit's words were found in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TextColumn {
    Ident,
    Comment,
    String,
}

/// One symbol, or one file for its text outside symbols, found by text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TextHit {
    pub id: NodeId,
    /// `file` or `symbol`.
    pub kind: NodeKind,
    /// The symbol's or file's name. Repository text.
    pub name: String,
    /// The path of the file.
    pub path: String,
    /// The file holding the hit (the hit itself for a file).
    pub file: NodeId,
    pub columns: Vec<TextColumn>,
    /// Up to [`MAX_TEXT_LINES`] matching lines.
    pub lines: Vec<HitLine>,
    /// How many distinct lines match in this hit, those in `lines` included
    /// (a count, not the lines): for a symbol hit the lines inside the
    /// symbol's own range (without the symbols nested in it), for a file hit
    /// the lines of the file outside its symbols. More than `lines.len()`
    /// when some are not shown.
    pub matching_lines: u32,
}

/// The answer to `search_text`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TextAnswer {
    pub query: String,
    pub hits: Vec<TextHit>,
    pub cancelled: bool,
    pub truncated: bool,
    /// Matches found, the sent hits included, counted up to
    /// [`MAX_COUNTED`]; `total - hits.len()` is how many more there are.
    pub total: u32,
    /// There may be more matches than `total` (the count stopped at
    /// [`MAX_COUNTED`], or a phrase was not checked past it).
    pub total_capped: bool,
    /// Why hits may be missing, for people ("no text index"). Empty when
    /// the search ran in full.
    pub notes: Vec<String>,
    /// Time spent searching, after the pause, ms.
    pub ms: f32,
}

/// How strongly a file matches a topic (decision 0038).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Strength {
    Strong,
    Likely,
    Mentioned,
}

/// Why a file matched a topic.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TopicReason {
    /// Words for people: "imports sqlx", "folder migrations/". Repository
    /// text.
    pub text: String,
    pub strength: Strength,
    /// Where it was seen: the file or one of its symbols.
    pub node: NodeId,
    /// The line it was seen on, when known.
    pub line: Option<HitLine>,
    /// Places in the file that gave the same reason; at least 1.
    pub count: u32,
}

/// One file about the topic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TopicHit {
    pub file: NodeId,
    pub path: String,
    pub strength: Strength,
    /// The best reasons, at most [`MAX_REASONS`].
    pub reasons: Vec<TopicReason>,
    /// Reasons left out.
    pub more_reasons: u32,
}

/// Matching files per strength, before any cap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StrengthCounts {
    pub strong: u32,
    pub likely: u32,
    pub mentioned: u32,
}

/// The answer to `search_topic`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TopicAnswer {
    pub query: String,
    /// The topic searched, by title ("Database"); `None` when the query
    /// was not a known topic and its own words were searched, or had no
    /// word to search.
    pub topic: Option<String>,
    /// Matches, Strong first, then by score.
    pub hits: Vec<TopicHit>,
    pub counts: StrengthCounts,
    pub cancelled: bool,
    pub truncated: bool,
    /// Matches found, the sent hits included, counted up to
    /// [`MAX_COUNTED`]; `total - hits.len()` is how many more there are.
    pub total: u32,
    /// There may be more matches than `total` (the count stopped at
    /// [`MAX_COUNTED`], or a phrase was not checked past it).
    pub total_capped: bool,
    /// Evidence that could not be looked at, or was capped, for people
    /// ("no text index"). Empty when every source ran in full.
    pub notes: Vec<String>,
    /// Time spent searching, after the pause, ms.
    pub ms: f32,
}

/// The search commands, as plain Rust: the desktop app implements them on
/// its search service; the snapshot viewer may later. Each may block.
pub trait SearchBackend: Send + Sync {
    /// Files and symbols by part of their name, best first, at most
    /// `limit` (capped at [`MAX_NAME_HITS`]). An empty query gives the
    /// highest-ranked files. `noRepository` when none is open, `notFound`
    /// while the index is not ready.
    fn search_names(&self, query: String, limit: u32) -> Result<NameAnswer, ApiError>;
    /// Full-text hits for the words of `query` (double quotes make a
    /// phrase, `*` after a word a prefix; the last word is also a prefix),
    /// after the pause.
    fn search_text(&self, query: String, limit: u32) -> Result<TextAnswer, ApiError>;
    /// Files about the topic or word `query`, after the pause.
    fn search_topic(&self, query: String, limit: u32) -> Result<TopicAnswer, ApiError>;
}

/// Rough JSON size of a string field: its bytes plus quotes and escapes.
#[must_use]
pub fn text_cost(s: &str) -> usize {
    s.len()
        + 2
        + s.bytes()
            .filter(|b| *b == b'"' || *b == b'\\' || *b < 0x20)
            .count()
            * 5
}

/// `text` as shown with a hit: trimmed, at most [`MAX_LINE_CHARS`]
/// characters, a cut marked with an ellipsis.
#[must_use]
pub fn clip_line(text: &str) -> String {
    let t = text.trim();
    match t.char_indices().nth(MAX_LINE_CHARS) {
        None => t.to_owned(),
        Some((cut, _)) => {
            let mut s = t[..cut].trim_end().to_owned();
            s.push('…');
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn name_answer_shape() {
        let a = NameAnswer {
            query: "ma".into(),
            hits: vec![NameHit {
                id: NodeId::from(atlas_core::NodeId(1)),
                kind: NodeKind::File,
                text: "main.rs".into(),
                field: NameField::Name,
                tier: MatchTier::WordStart,
                matched: vec![0, 1],
                path: Some("src/main.rs".into()),
                rank: 0.0,
            }],
            cancelled: false,
            truncated: false,
            total: 1,
            total_capped: false,
            ms: 0.5,
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["hits"][0]["tier"], json!("wordStart"));
        assert_eq!(v["hits"][0]["field"], json!("name"));
        assert_eq!(v["hits"][0]["id"], json!("0000000000000001"));
        assert_eq!(serde_json::from_value::<NameAnswer>(v).unwrap(), a);
    }

    #[test]
    fn topic_answer_shape() {
        let a = TopicAnswer {
            query: "database".into(),
            topic: Some("Database".into()),
            hits: vec![TopicHit {
                file: NodeId::from(atlas_core::NodeId(2)),
                path: "db.rs".into(),
                strength: Strength::Strong,
                reasons: vec![TopicReason {
                    text: "imports sqlx".into(),
                    strength: Strength::Strong,
                    node: NodeId::from(atlas_core::NodeId(2)),
                    line: Some(HitLine {
                        line: 1,
                        text: "use sqlx;".into(),
                    }),
                    count: 1,
                }],
                more_reasons: 0,
            }],
            counts: StrengthCounts {
                strong: 1,
                likely: 0,
                mentioned: 0,
            },
            cancelled: false,
            truncated: false,
            total: 1,
            total_capped: false,
            notes: vec![],
            ms: 1.0,
        };
        let v = serde_json::to_value(&a).unwrap();
        assert_eq!(v["hits"][0]["moreReasons"], json!(0));
        assert_eq!(v["hits"][0]["strength"], json!("strong"));
        assert_eq!(serde_json::from_value::<TopicAnswer>(v).unwrap(), a);
    }

    #[test]
    fn clip_line_trims_and_cuts_on_characters() {
        assert_eq!(clip_line("  let x = 1;  "), "let x = 1;");
        let long = "é".repeat(MAX_LINE_CHARS + 10);
        let c = clip_line(&long);
        assert_eq!(c.chars().count(), MAX_LINE_CHARS + 1);
        assert!(c.ends_with('…'));
        assert_eq!(clip_line(&"a".repeat(MAX_LINE_CHARS)).len(), MAX_LINE_CHARS);
    }

    #[test]
    fn text_cost_counts_escapes() {
        assert_eq!(text_cost("ab"), 4);
        assert_eq!(text_cost("a\"b"), 10);
    }
}
