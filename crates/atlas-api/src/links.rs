//! Connection and tool queries (#423): everything the inspector and the
//! tools panel read about edges. The edges in and out of a node grouped by
//! kind and confidence, the code sites of one edge, blast radius, the paths
//! between two nodes, cycles, unused code and hubs (SDD 6.1 to 6.5).
//!
//! Every answer is a list that grows with the repository, so every one is a
//! [`crate::frame::FrameKind::Links`] frame: a [`LinksMeta`] whose
//! [`LinksSummary`] says which query it answers, and rows of one layout
//! ([`LinkRow`]). The fields a query does not use are zero.
//!
//! # Grain (open question Q17)
//!
//! Edges in memory join files. A symbol's connections come from the store at
//! symbol grain. Blast radius of a symbol takes its first hop from the
//! symbol's own edges in the store and later hops at file grain; paths
//! between symbols run between their files. [`LinksMeta::grain`] says which
//! was used: `symbol` when any part of the answer came from symbol edges.
//!
//! # `links` payload (little-endian)
//!
//! A `u32` row count `n`, then `n` rows of [`LINK_ROW_LEN`] bytes:
//!
//! | bytes | field |
//! | --- | --- |
//! | 0..8 | `id: u64` |
//! | 8 | node kind (`atlas_core::NodeKind` number) |
//! | 9 | direction: 0 none, 1 out, 2 in |
//! | 10 | edge kind: 0 none, else the `atlas_core::EdgeKind` number + 1 |
//! | 11 | confidence: 0 none, else the `atlas_core::Confidence` number + 1 |
//! | 12 | depth |
//! | 13 | unused level: 0 none, 1 possibly unused, 2 unused |
//! | 14..16 | zero |
//! | 16..20 | `count: u32` |
//! | 20..24 | `group: u32` |
//! | 24..28 | `line: u32` |
//!
//! then, per row in row order, the name and then the path, each a `u16`
//! byte length and that many UTF-8 bytes.
//!
//! What each query puts in a row:
//!
//! | query | row | used fields |
//! | --- | --- | --- |
//! | connections | the node at the other end | direction, edge kind, confidence, `count` (references) |
//! | sites | the file the site is in | edge kind, `line` (1-based) |
//! | blast radius | a dependant file | depth (1 is a direct dependant) |
//! | paths | one step of a path | `group` (path number), `count` (step, 0 is the start), confidence (of the edge from the step before; on step 0, the path's weakest link) |
//! | cycles | a member | `group` (cycle number), `count` (1-based place on the drawn loop, 0 when off it) |
//! | unused | a file or symbol | unused level, `count` (a file's lines), `line` (a symbol's first line) |
//! | hubs | a hub file | `count` (non-test files that depend on it directly) |

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::frame::{Frame, FrameError, FrameKind, FrameMeta, LINK_ROW_LEN};
use crate::{NodeId, NodeKind, NodeRef};

/// The most rows one answer sends; [`LinksMeta::total`] stays the true count.
pub const MAX_LINK_ROWS: usize = 100_000;

/// What the tools ask for when they give no depth (SDD 6.5).
pub const DEFAULT_BLAST_DEPTH: u32 = 2;
/// The deepest blast radius a request may ask for.
pub const MAX_BLAST_DEPTH: u32 = 16;
/// The most paths `get_paths_between` returns when asked for none or for 0
/// (open question Q15).
pub const DEFAULT_MAX_PATHS: u32 = 20;
/// The most paths a request may ask for.
pub const MAX_PATHS: u32 = 200;

/// Shown with every unused answer until entry points exist (SDD 6.5, M3).
pub const PROVISIONAL_NOTE: &str = "Found by static analysis and provisional until entry points \
    and adapters exist: main functions, test runners, framework handlers and scripts can look \
    unused. Files with an exported symbol, entry-named files and test files are never listed.";

/// The kind of a connection (SDD 6.1). Mirrors `atlas_core::EdgeKind`; the
/// conversions match exhaustively.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type,
)]
#[serde(rename_all = "camelCase")]
pub enum EdgeKind {
    Imports,
    Calls,
    UsesType,
    Inherits,
    Reads,
    Writes,
    Sends,
    Receives,
    Loads,
    ConfiguredBy,
    Tests,
    Generates,
    ChangesWith,
}

impl From<atlas_core::EdgeKind> for EdgeKind {
    fn from(k: atlas_core::EdgeKind) -> Self {
        use atlas_core::EdgeKind as C;
        match k {
            C::Imports => EdgeKind::Imports,
            C::Calls => EdgeKind::Calls,
            C::UsesType => EdgeKind::UsesType,
            C::Inherits => EdgeKind::Inherits,
            C::Reads => EdgeKind::Reads,
            C::Writes => EdgeKind::Writes,
            C::Sends => EdgeKind::Sends,
            C::Receives => EdgeKind::Receives,
            C::Loads => EdgeKind::Loads,
            C::ConfiguredBy => EdgeKind::ConfiguredBy,
            C::Tests => EdgeKind::Tests,
            C::Generates => EdgeKind::Generates,
            C::ChangesWith => EdgeKind::ChangesWith,
        }
    }
}

impl From<EdgeKind> for atlas_core::EdgeKind {
    fn from(k: EdgeKind) -> Self {
        use atlas_core::EdgeKind as C;
        match k {
            EdgeKind::Imports => C::Imports,
            EdgeKind::Calls => C::Calls,
            EdgeKind::UsesType => C::UsesType,
            EdgeKind::Inherits => C::Inherits,
            EdgeKind::Reads => C::Reads,
            EdgeKind::Writes => C::Writes,
            EdgeKind::Sends => C::Sends,
            EdgeKind::Receives => C::Receives,
            EdgeKind::Loads => C::Loads,
            EdgeKind::ConfiguredBy => C::ConfiguredBy,
            EdgeKind::Tests => C::Tests,
            EdgeKind::Generates => C::Generates,
            EdgeKind::ChangesWith => C::ChangesWith,
        }
    }
}

/// How sure Atlas is of an edge (SDD 6.2), lowest first. Mirrors
/// `atlas_core::Confidence`.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type,
)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    Possible,
    Likely,
    Resolved,
    Exact,
}

impl From<atlas_core::Confidence> for Confidence {
    fn from(c: atlas_core::Confidence) -> Self {
        use atlas_core::Confidence as C;
        match c {
            C::Possible => Confidence::Possible,
            C::Likely => Confidence::Likely,
            C::Resolved => Confidence::Resolved,
            C::Exact => Confidence::Exact,
        }
    }
}

impl From<Confidence> for atlas_core::Confidence {
    fn from(c: Confidence) -> Self {
        use atlas_core::Confidence as C;
        match c {
            Confidence::Possible => C::Possible,
            Confidence::Likely => C::Likely,
            Confidence::Resolved => C::Resolved,
            Confidence::Exact => C::Exact,
        }
    }
}

/// Which way a connection runs, seen from the node asked about.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type,
)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    /// The node depends on, calls or otherwise points at the other end.
    Out,
    /// The other end points at the node.
    In,
}

/// The grain an answer was computed at (Q17).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Grain {
    /// Every edge used joins files (symbol ends mapped to their file).
    File,
    /// Some edges used join symbols (read from the store).
    Symbol,
}

/// Which way the paths of `get_paths_between` run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum PathDirection {
    /// `from` depends on `to` through each path.
    FromTo,
    /// No path from `from` to `to`; `to` depends on `from` through each.
    ToFrom,
    /// No path either way.
    None,
}

/// How sure the unused tool is (SDD 6.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UnusedLevel {
    /// Only Possible edges point at it.
    PossiblyUnused,
    /// Nothing points at it.
    Unused,
}

/// One group of a node's connections: same direction, kind and confidence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionGroup {
    pub direction: Direction,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    /// Rows (distinct other nodes) in the group.
    pub nodes: u32,
    /// References behind them: the sum of the rows' `count`.
    pub references: u32,
}

/// How many results lie in one district.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DistrictCount {
    pub district: NodeRef,
    pub count: u32,
}

/// What a `links` frame answers, with the totals the rows alone cannot
/// give. Tagged by `query` on the wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "query",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LinksSummary {
    /// Everything in and out of `node`. A module, district or region stands
    /// for the files under it; edges between them are left out.
    Connections {
        node: NodeRef,
        /// Ordered by direction (out first), kind, then confidence from
        /// highest.
        groups: Vec<ConnectionGroup>,
    },
    /// The code sites of the edge `src` to `dst` of `kind`. Between files,
    /// the sites of every symbol edge the file edge stands for.
    Sites {
        src: NodeId,
        dst: NodeId,
        kind: EdgeKind,
    },
    /// What depends on `node`, to `depth` layers.
    BlastRadius {
        node: NodeRef,
        depth: u32,
        /// Dependants per layer: element 0 is layer 1.
        per_depth: Vec<u32>,
        /// Dependants per district, most first, then by path.
        per_district: Vec<DistrictCount>,
    },
    /// The shortest dependency paths between two nodes.
    Paths {
        from: NodeRef,
        to: NodeRef,
        direction: PathDirection,
        /// Paths found (rows are grouped by path).
        paths: u32,
    },
    /// Dependency cycles, largest first (open question Q11: one per
    /// strongly connected component).
    Cycles {
        /// Between modules rather than files.
        modules: bool,
        /// The member count of each cycle, by `group`.
        sizes: Vec<u32>,
    },
    /// Files and symbols nothing depends on (provisional).
    Unused {
        files: u32,
        possibly_unused_files: u32,
        symbols: u32,
        possibly_unused_symbols: u32,
        /// For people: why the list is provisional.
        note: String,
    },
    /// Files more than 5% of the non-test files depend on directly, and at
    /// least 20 (SDD 6.3).
    Hubs { non_test_files: u32 },
}

/// Metadata of a `links` frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LinksMeta {
    /// Rows the whole answer has; at least the rows in this frame (at most
    /// [`MAX_LINK_ROWS`] are sent).
    pub total: u32,
    pub grain: Grain,
    /// Possible edges were followed (the toggle of SDD 6.2).
    pub include_possible: bool,
    pub summary: LinksSummary,
}

impl FrameMeta for LinksMeta {
    const KIND: FrameKind = FrameKind::Links;
}

/// One row of a `links` frame. What each field means depends on the query
/// (the table in the module documentation).
#[derive(Clone, Debug, PartialEq)]
pub struct LinkRow {
    /// The core node id, raw. The page formats it as 16 hex digits.
    pub id: u64,
    pub kind: NodeKind,
    pub direction: Option<Direction>,
    pub edge_kind: Option<EdgeKind>,
    pub confidence: Option<Confidence>,
    pub depth: u8,
    pub level: Option<UnusedLevel>,
    pub count: u32,
    pub group: u32,
    pub line: u32,
    /// Display name. Repository text: insert as text, never as HTML.
    pub name: String,
    /// Repository-relative path (a symbol's is its file's); empty when the
    /// node has none.
    pub path: String,
}

impl LinkRow {
    /// A row for `id` with every query field zero.
    #[must_use]
    pub fn node(id: u64, kind: NodeKind, name: String, path: String) -> Self {
        LinkRow {
            id,
            kind,
            direction: None,
            edge_kind: None,
            confidence: None,
            depth: 0,
            level: None,
            count: 0,
            group: 0,
            line: 0,
            name,
            path,
        }
    }
}

fn direction_byte(d: Option<Direction>) -> u8 {
    match d {
        None => 0,
        Some(Direction::Out) => 1,
        Some(Direction::In) => 2,
    }
}

fn level_byte(l: Option<UnusedLevel>) -> u8 {
    match l {
        None => 0,
        Some(UnusedLevel::PossiblyUnused) => 1,
        Some(UnusedLevel::Unused) => 2,
    }
}

/// `s` cut to at most 65,535 bytes at a character boundary.
fn cut(s: &str) -> &str {
    let mut end = s.len().min(u16::MAX as usize);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Encodes a `links` frame. A name or path longer than 65,535 bytes is cut
/// at a character boundary.
pub fn encode_links(meta: &LinksMeta, rows: &[LinkRow]) -> Result<Vec<u8>, FrameError> {
    let count = u32::try_from(rows.len()).map_err(|_| FrameError::TooLarge)?;
    let strings: usize = rows
        .iter()
        .map(|r| 4 + cut(&r.name).len() + cut(&r.path).len())
        .sum();
    let mut payload = Vec::with_capacity(4 + rows.len() * LINK_ROW_LEN + strings);
    payload.extend_from_slice(&count.to_le_bytes());
    for r in rows {
        payload.extend_from_slice(&r.id.to_le_bytes());
        payload.push(atlas_core::NodeKind::from(r.kind).value());
        payload.push(direction_byte(r.direction));
        payload.push(
            r.edge_kind
                .map_or(0, |k| atlas_core::EdgeKind::from(k).value() + 1),
        );
        payload.push(
            r.confidence
                .map_or(0, |c| atlas_core::Confidence::from(c).value() + 1),
        );
        payload.push(r.depth);
        payload.push(level_byte(r.level));
        payload.extend_from_slice(&[0, 0]);
        payload.extend_from_slice(&r.count.to_le_bytes());
        payload.extend_from_slice(&r.group.to_le_bytes());
        payload.extend_from_slice(&r.line.to_le_bytes());
    }
    for r in rows {
        for s in [cut(&r.name), cut(&r.path)] {
            payload.extend_from_slice(&(s.len() as u16).to_le_bytes());
            payload.extend_from_slice(s.as_bytes());
        }
    }
    Frame::new(meta.clone(), payload).encode()
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// Decodes a `links` frame. Never panics.
pub fn decode_links(bytes: &[u8]) -> Result<(LinksMeta, Vec<LinkRow>), FrameError> {
    let frame = Frame::<LinksMeta>::decode(bytes)?;
    let p = &frame.payload;
    let bad = FrameError::BadPayload;
    if p.len() < 4 {
        return Err(bad("no row count"));
    }
    let n = u32_at(p, 0) as usize;
    let rows_end = n
        .checked_mul(LINK_ROW_LEN)
        .and_then(|r| r.checked_add(4))
        .filter(|&e| e <= p.len())
        .ok_or(bad("rows exceed the payload"))?;
    let mut at = rows_end;
    let string = |at: &mut usize| -> Result<String, FrameError> {
        let len_end = at.checked_add(2).filter(|&e| e <= p.len());
        let len_end = len_end.ok_or(bad("names exceed the payload"))?;
        let len = u16::from_le_bytes([p[*at], p[*at + 1]]) as usize;
        let s = p
            .get(len_end..len_end + len)
            .ok_or(bad("names exceed the payload"))?;
        let s = std::str::from_utf8(s).map_err(|_| bad("name is not UTF-8"))?;
        *at = len_end + len;
        Ok(s.to_owned())
    };
    let mut rows = Vec::with_capacity(n);
    for i in 0..n {
        let r = &p[4 + i * LINK_ROW_LEN..4 + (i + 1) * LINK_ROW_LEN];
        let kind = atlas_core::NodeKind::from_value(r[8]).ok_or(bad("unknown node kind"))?;
        let direction = match r[9] {
            0 => None,
            1 => Some(Direction::Out),
            2 => Some(Direction::In),
            _ => return Err(bad("unknown direction")),
        };
        let edge_kind = match r[10] {
            0 => None,
            v => Some(
                atlas_core::EdgeKind::from_value(v - 1)
                    .ok_or(bad("unknown edge kind"))?
                    .into(),
            ),
        };
        let confidence = match r[11] {
            0 => None,
            v => Some(
                atlas_core::Confidence::from_value(v - 1)
                    .ok_or(bad("unknown confidence"))?
                    .into(),
            ),
        };
        let level = match r[13] {
            0 => None,
            1 => Some(UnusedLevel::PossiblyUnused),
            2 => Some(UnusedLevel::Unused),
            _ => return Err(bad("unknown unused level")),
        };
        let name = string(&mut at)?;
        let path = string(&mut at)?;
        rows.push(LinkRow {
            id: u64::from_le_bytes(r[0..8].try_into().unwrap()),
            kind: kind.into(),
            direction,
            edge_kind,
            confidence,
            depth: r[12],
            level,
            count: u32_at(r, 16),
            group: u32_at(r, 20),
            line: u32_at(r, 24),
            name,
            path,
        });
    }
    if at != p.len() {
        return Err(bad("bytes after the last name"));
    }
    Ok((frame.meta, rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: u64) -> NodeRef {
        NodeRef {
            id: NodeId::from(atlas_core::NodeId(id)),
            kind: NodeKind::File,
            name: "a.rs".into(),
            path: Some("src/a.rs".into()),
        }
    }

    pub fn rows(n: usize) -> Vec<LinkRow> {
        (0..n)
            .map(|i| LinkRow {
                id: (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | (1 << 63),
                kind: atlas_core::NodeKind::from_value((i % 8) as u8)
                    .unwrap()
                    .into(),
                direction: [None, Some(Direction::Out), Some(Direction::In)][i % 3],
                edge_kind: (i % 14 != 13).then(|| {
                    atlas_core::EdgeKind::from_value((i % 14) as u8)
                        .unwrap()
                        .into()
                }),
                confidence: (i % 5 != 4).then(|| {
                    atlas_core::Confidence::from_value((i % 5) as u8)
                        .unwrap()
                        .into()
                }),
                depth: (i % 256) as u8,
                level: [
                    None,
                    Some(UnusedLevel::PossiblyUnused),
                    Some(UnusedLevel::Unused),
                ][i % 3],
                count: i as u32 * 3,
                group: u32::MAX - i as u32,
                line: i as u32 + 1,
                name: format!("名前-{i}"),
                path: if i % 4 == 0 {
                    String::new()
                } else {
                    format!("src/dir{}/ファイル-{i}.rs", i % 7)
                },
            })
            .collect()
    }

    fn meta() -> LinksMeta {
        LinksMeta {
            total: 9,
            grain: Grain::Symbol,
            include_possible: true,
            summary: LinksSummary::Connections {
                node: node(1),
                groups: vec![ConnectionGroup {
                    direction: Direction::In,
                    kind: EdgeKind::UsesType,
                    confidence: Confidence::Exact,
                    nodes: 2,
                    references: 5,
                }],
            },
        }
    }

    #[test]
    fn edge_kind_and_confidence_mirror_core() {
        for k in atlas_core::EdgeKind::ALL {
            assert_eq!(atlas_core::EdgeKind::from(EdgeKind::from(k)), k);
        }
        for c in atlas_core::Confidence::ALL {
            assert_eq!(atlas_core::Confidence::from(Confidence::from(c)), c);
            // Ordered alike.
            for d in atlas_core::Confidence::ALL {
                assert_eq!(c < d, Confidence::from(c) < Confidence::from(d));
            }
        }
        assert_eq!(
            serde_json::to_value(EdgeKind::UsesType).unwrap(),
            "usesType"
        );
        assert_eq!(
            serde_json::to_value(EdgeKind::ConfiguredBy).unwrap(),
            "configuredBy"
        );
    }

    #[test]
    fn links_round_trip() {
        for n in [0, 1, 1000] {
            let r = rows(n);
            let bytes = encode_links(&meta(), &r).unwrap();
            assert_eq!(decode_links(&bytes).unwrap(), (meta(), r));
        }
    }

    #[test]
    fn long_strings_are_cut_on_a_character_boundary() {
        let mut r = rows(1);
        r[0].name = "é".repeat(40_000);
        r[0].path = "x".repeat(70_000);
        let (_, back) = decode_links(&encode_links(&meta(), &r).unwrap()).unwrap();
        assert_eq!(back[0].name.len(), 65_534);
        assert_eq!(back[0].path.len(), 65_535);
    }

    #[test]
    fn decode_refuses_bad_payloads() {
        let good = encode_links(&meta(), &rows(3)).unwrap();
        let start = good.len() - Frame::<LinksMeta>::decode(&good).unwrap().payload.len();
        let payload = good[start..].to_vec();
        let rebuild = |p: Vec<u8>| Frame::new(meta(), p).encode().unwrap();
        for cut in 0..payload.len() {
            assert!(
                decode_links(&rebuild(payload[..cut].to_vec())).is_err(),
                "{cut}"
            );
        }
        for (byte, value) in [(8, 200), (9, 3), (10, 14), (11, 5), (13, 3)] {
            let mut p = payload.clone();
            p[4 + byte] = value;
            assert!(decode_links(&rebuild(p)).is_err(), "{byte}");
        }
        let mut huge = payload.clone();
        huge[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_links(&rebuild(huge)).is_err());
        let mut extra = payload;
        extra.push(0);
        assert!(decode_links(&rebuild(extra)).is_err());
        // A frame of another kind.
        let other =
            crate::frame::encode_node_list(&crate::frame::NodeListMeta::default(), &[]).unwrap();
        assert!(matches!(
            decode_links(&other),
            Err(FrameError::WrongKind { .. })
        ));
    }

    #[test]
    fn summary_shapes() {
        let v = serde_json::to_value(meta()).unwrap();
        assert_eq!(
            v,
            json!({
                "total": 9, "grain": "symbol", "includePossible": true,
                "summary": {
                    "query": "connections",
                    "node": {"id": "0000000000000001", "kind": "file", "name": "a.rs", "path": "src/a.rs"},
                    "groups": [{"direction": "in", "kind": "usesType", "confidence": "exact",
                                "nodes": 2, "references": 5}]
                }
            })
        );
        let blast = LinksSummary::BlastRadius {
            node: node(2),
            depth: 2,
            per_depth: vec![3, 1],
            per_district: vec![DistrictCount {
                district: node(3),
                count: 4,
            }],
        };
        let v = serde_json::to_value(&blast).unwrap();
        assert_eq!(v["query"], "blastRadius");
        assert_eq!(v["perDepth"], json!([3, 1]));
        assert_eq!(v["perDistrict"][0]["count"], 4);
        let paths = LinksSummary::Paths {
            from: node(1),
            to: node(2),
            direction: PathDirection::ToFrom,
            paths: 1,
        };
        assert_eq!(serde_json::to_value(&paths).unwrap()["direction"], "toFrom");
        let unused = LinksSummary::Unused {
            files: 1,
            possibly_unused_files: 2,
            symbols: 3,
            possibly_unused_symbols: 4,
            note: PROVISIONAL_NOTE.into(),
        };
        let v = serde_json::to_value(&unused).unwrap();
        assert_eq!(v["possiblyUnusedSymbols"], 4);
        for s in [
            blast,
            paths,
            unused,
            LinksSummary::Hubs { non_test_files: 9 },
            LinksSummary::Cycles {
                modules: true,
                sizes: vec![3],
            },
            LinksSummary::Sites {
                src: NodeId::from(atlas_core::NodeId(1)),
                dst: NodeId::from(atlas_core::NodeId(2)),
                kind: EdgeKind::Calls,
            },
        ] {
            let v = serde_json::to_value(&s).unwrap();
            assert_eq!(serde_json::from_value::<LinksSummary>(v).unwrap(), s);
        }
    }
}
