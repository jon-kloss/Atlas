//! The briefing and the "Show me around" tour as the interface reads them
//! (story #367; SDD 11.1, 11.2; decisions 0039 and 0040).
//!
//! `atlas-index` computes the briefing with every sentence's template,
//! values and sources (`atlas_index::briefing`, story #366). The interface
//! needs only the words and the places they name, so `atlas-app` converts
//! that into these types. The "who to ask" row is never sent: it would need
//! author names (personal data) and CODEOWNERS, and M2 has neither on
//! screen.
//!
//! The answer can pass 8 KB (the fixture repository's briefing is about
//! 20 KB in its full form), so `get_briefing` answers with a `bytes` frame
//! whose media type is [`BRIEFING_MEDIA_TYPE`] and whose payload is the JSON
//! of [`Briefing`]. Repository text (quotes, paths, names) is data: the
//! interface inserts it as text, never as HTML.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::NodeRef;

/// The media type of the `bytes` frame `get_briefing` answers with.
pub const BRIEFING_MEDIA_TYPE: &str = "application/vnd.atlas.briefing+json";

/// The briefing rows the interface shows, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum BriefingRowKind {
    WhatThisIs,
    Parts,
    FrontDoor,
    Landmarks,
    OutsideWorld,
    WhereTheActionIs,
    WatchOut,
    BigPicture,
    Boundaries,
}

/// Text quoted from a file of the repository, as written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BriefingQuote {
    /// The file it is quoted from.
    pub file: NodeRef,
    /// 1-based first and last line, when known.
    pub lines: Option<[u32; 2]>,
    /// The manifest field, for a description.
    pub field: Option<String>,
    /// Repository text: insert as text, never as HTML.
    pub text: String,
    /// The text was cut short.
    pub cut: bool,
}

/// One briefing row: a quote, sentences, and the places it flies to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BriefingRow {
    pub kind: BriefingRowKind,
    pub quote: Option<BriefingQuote>,
    /// Sentences, in order.
    pub lines: Vec<String>,
    /// The places the row names; each is a link that flies there.
    pub places: Vec<NodeRef>,
    /// What the row needed and did not have, as a sentence.
    pub missing: Option<String>,
}

/// The purpose line of one unit (a district or a package).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BriefingPurpose {
    pub unit: NodeRef,
    /// The line. A quote from the manifest or a README when `quoted`.
    pub text: String,
    pub quoted: bool,
}

/// A kind of big-picture document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DocKind {
    Architecture,
    Contributing,
    Decisions,
    DocsFolder,
}

/// A document or folder of the repository's own big picture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BriefingDoc {
    pub kind: DocKind,
    pub place: NodeRef,
}

/// The six stops of the first tour (decision 0040).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum StopKind {
    City,
    FrontDoor,
    OnePathThrough,
    Heart,
    OutsideWorld,
    WhereNext,
}

/// A feature a stop hands the user to (decision 0039). The interface shows
/// only the hand-offs whose feature exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "feature", rename_all = "camelCase")]
pub enum Handoff {
    /// The whole map.
    Map,
    /// The code panel at a file.
    Code { node: NodeRef },
    /// The reading order from a focus point (SDD 11.3).
    ReadingOrder { from: NodeRef },
    /// Blast radius of a file.
    BlastRadius { node: NodeRef },
    /// The search box, with a query when there is one.
    Search { query: Option<String> },
    /// The timeline.
    Timeline,
    /// Learning mode (SDD 11.7).
    LearningMode,
}

/// One tour stop. The camera target is nodes, not coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TourStop {
    pub kind: StopKind,
    /// What the camera frames; empty means the whole city.
    pub camera: Vec<NodeRef>,
    /// The nodes lit at this stop (at most 12).
    pub focus: Vec<NodeRef>,
    pub lines: Vec<String>,
    pub handoffs: Vec<Handoff>,
    /// What the stop needed and did not have, as a sentence.
    pub missing: Option<String>,
}

/// The briefing of the open repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Briefing {
    /// The rows of the short form, in order (those of what this is, parts
    /// and front door that have data).
    pub short: Vec<BriefingRowKind>,
    /// Every row, the short ones included, in order.
    pub rows: Vec<BriefingRow>,
    pub purposes: Vec<BriefingPurpose>,
    pub big_picture: Vec<BriefingDoc>,
    /// The six stops, in order.
    pub tour: Vec<TourStop>,
    /// Data the index does not hold, as sentences, once each.
    pub missing: Vec<String>,
}

/// How far the user got with the first tour of a repository.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TourProgress {
    #[default]
    NotStarted,
    /// Started and left before the last stop; it can be taken up again.
    Paused,
    Done,
    Skipped,
}

/// What the user has already seen of the first open of a repository, kept
/// per repository in the cache folder (never in the repository), so the
/// briefing's first view and the tour offer are shown once (decision 0039).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FirstOpen {
    /// The repository has been shown once in its first view (the default
    /// view: Structure lens, the whole city at its opening level).
    pub first_view_done: bool,
    pub tour: TourProgress,
    /// The stop the tour was left at (0-based), for "return to the tour".
    pub stop: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;

    fn place() -> NodeRef {
        NodeRef {
            id: crate::NodeId("00000000000000ff".into()),
            kind: NodeKind::File,
            name: "main.rs".into(),
            path: Some("src/main.rs".into()),
        }
    }

    #[test]
    fn handoffs_are_tagged_by_feature() {
        let j = serde_json::to_string(&Handoff::Code { node: place() }).unwrap();
        assert!(j.starts_with(r#"{"feature":"code","node":"#), "{j}");
        let j = serde_json::to_string(&Handoff::Search { query: None }).unwrap();
        assert_eq!(j, r#"{"feature":"search","query":null}"#);
        let j = serde_json::to_string(&Handoff::LearningMode).unwrap();
        assert_eq!(j, r#"{"feature":"learningMode"}"#);
    }

    #[test]
    fn first_open_round_trips_in_camel_case() {
        let f = FirstOpen {
            first_view_done: true,
            tour: TourProgress::Paused,
            stop: 3,
        };
        let j = serde_json::to_string(&f).unwrap();
        assert_eq!(j, r#"{"firstViewDone":true,"tour":"paused","stop":3}"#);
        assert_eq!(serde_json::from_str::<FirstOpen>(&j).unwrap(), f);
        assert_eq!(FirstOpen::default().tour, TourProgress::NotStarted);
    }
}
