//! The binary frame: one self-describing message for payloads that grow
//! with the repository (SDD 18.8: file contents and long lists never travel
//! as JSON).
//!
//! # Layout (little-endian)
//!
//! | bytes | meaning |
//! | --- | --- |
//! | 0..4 | magic `ATLF` |
//! | 4..6 | version, `u16`, currently 1 |
//! | 6..8 | kind, `u16` ([`FrameKind`]) |
//! | 8..12 | metadata length `m`, `u32` |
//! | 12..16 | payload length `p`, `u32` |
//! | 16..16+m | metadata: UTF-8 JSON of the type the kind names |
//! | 16+m..16+m+p | payload: raw bytes |
//!
//! The TypeScript decoder is `ui/src/api/frame.ts`; both sides are tested
//! against `ui/src/api/frame.fixture.json`.
//!
//! # `NodeList` payload
//!
//! A `u32` row count `n`, then `n` rows of 16 bytes (`id: u64`, `kind: u8`,
//! `flags: u8`, two zero bytes, `value: f32`), then one name per row in row
//! order, each a `u16` byte length and that many UTF-8 bytes.
//!
//! # `Rects` payload
//!
//! `count` rows (from [`MinimapMeta`]) of 20 bytes each: `x: f32`, `y: f32`,
//! `w: f32`, `h: f32`, `category: u16`, `kind: u8`, one zero byte. `x` and
//! `y` are the south-west corner in cells east and north of
//! `MinimapMeta::bounds`' south-west corner; `w` and `h` are the size in
//! cells. `kind` is 0 for a region and 1 for a district. `category` is the
//! index of the plate colour (`ui/src/theme.ts` `categoryColour`).
//!
//! # `Spans` payload
//!
//! `count` rows (from [`SpansMeta`]) of 12 bytes each: `start: u32`,
//! `end: u32`, `class: u8`, three zero bytes. `start` and `end` are editor
//! offsets: UTF-16 code units from the start of the text the editor holds.
//! Rows are sorted and do not overlap. `class` indexes
//! [`SpansMeta::class_names`].
//!
//! # `Links` payload
//!
//! Rows of [`LINK_ROW_LEN`] bytes with a name and a path each, described by
//! [`crate::links::LinksMeta`]; the layout is in [`crate::links`] (#423).

use std::fmt;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use specta::Type;

/// The first four bytes of every frame.
pub const MAGIC: [u8; 4] = *b"ATLF";
/// The layout version this code writes and reads.
pub const VERSION: u16 = 1;
/// Bytes before the metadata.
pub const HEADER_LEN: usize = 16;
/// Bytes per `NodeList` row, before the names.
pub const ROW_LEN: usize = 16;
/// Bytes per `Spans` row.
pub const SPAN_LEN: usize = 12;
/// Bytes per `Rects` row.
pub const RECT_LEN: usize = 20;
/// Bytes per `Links` row, before the names and paths.
pub const LINK_ROW_LEN: usize = 28;

/// What a frame carries. Later stories add kinds; a number is never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum FrameKind {
    /// Opaque bytes, such as file text, described by [`BytesMeta`].
    Bytes = 1,
    /// Rows of nodes, described by [`NodeListMeta`].
    NodeList = 2,
    /// Syntax highlight spans, described by [`SpansMeta`] (#140).
    Spans = 3,
    /// A file of the repository for the code panel, described by
    /// [`FileMeta`] (#142); the payload is the editor text as UTF-8.
    File = 4,
    /// Rectangles of the city for the minimap, described by
    /// [`MinimapMeta`] (#134).
    Rects = 5,
    /// The answer of a connection or tool query, described by
    /// [`crate::links::LinksMeta`] (#423).
    Links = 6,
}

impl FrameKind {
    pub fn from_u16(v: u16) -> Option<Self> {
        match v {
            1 => Some(FrameKind::Bytes),
            2 => Some(FrameKind::NodeList),
            3 => Some(FrameKind::Spans),
            4 => Some(FrameKind::File),
            5 => Some(FrameKind::Rects),
            6 => Some(FrameKind::Links),
            _ => None,
        }
    }
}

/// Metadata of a `Bytes` frame.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BytesMeta {
    /// What the bytes are, for the receiver to branch on (for example
    /// `"text/utf-8"`). Chosen by the command that sends the frame.
    pub media_type: String,
}

/// Metadata of a `NodeList` frame.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NodeListMeta {
    /// Rows the whole result has; at least the rows in this frame.
    pub total: u32,
    /// What each row's `value` measures, for display (empty when unused).
    pub value_unit: String,
}

/// Metadata of a `Spans` frame.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SpansMeta {
    /// Rows in the payload.
    pub count: u32,
    /// Why there are no spans although the language has a grammar (a size
    /// limit, deep nesting, a stopped request). `None` otherwise.
    pub skipped: Option<String>,
    /// Names of the classes, indexed by a row's `class` byte.
    pub class_names: Vec<String>,
}

/// Metadata of a `File` frame (#142). The payload is the editor text as
/// UTF-8 (see [`crate::file`]); empty for a binary file and for a file too
/// large to send.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileMeta {
    pub node: crate::NodeId,
    /// The file name. Repository text: insert as text, never as HTML.
    pub name: String,
    /// Bytes on disk. A number, exact below 2^53 bytes.
    pub len: f64,
    /// Lines in the file (a last line without an ending counts).
    pub lines: u32,
    pub encoding: crate::file::Encoding,
    pub line_ending: crate::file::LineEnding,
    /// Why the file may not be edited; `None` when it may.
    pub read_only: Option<crate::file::ReadOnlyReason>,
    pub binary: bool,
    /// The payload holds the text. False for binary files and files over
    /// `text_limit` bytes.
    pub has_text: bool,
    /// Bytes above which a file's text is not sent (64,000,000), for the
    /// page to show when `has_text` is false.
    pub text_limit: f64,
    /// BLAKE3 of the bytes on disk, 64 hex digits: the `expected_hash` of
    /// the next save.
    pub disk_hash: String,
}

/// Metadata of a `Rects` frame (#134): the city's outline for the minimap.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MinimapMeta {
    /// The city in world cells: `[west, south, east, north]`, x east and y
    /// north. Row positions are relative to its south-west corner.
    pub bounds: [f64; 4],
    /// Rows in the payload.
    pub count: u32,
    /// The `layoutGeneration` these rows were built for.
    pub generation: u32,
    /// The rows are regions (the project has more than 24 units) rather than
    /// districts.
    pub regions: bool,
    /// Some rows were left out to stay within the row cap: the smallest.
    pub simplified: bool,
}

/// Ties a metadata type to its frame kind.
pub trait FrameMeta: Serialize + DeserializeOwned {
    const KIND: FrameKind;
}
impl FrameMeta for BytesMeta {
    const KIND: FrameKind = FrameKind::Bytes;
}
impl FrameMeta for NodeListMeta {
    const KIND: FrameKind = FrameKind::NodeList;
}
impl FrameMeta for SpansMeta {
    const KIND: FrameKind = FrameKind::Spans;
}
impl FrameMeta for FileMeta {
    const KIND: FrameKind = FrameKind::File;
}
impl FrameMeta for MinimapMeta {
    const KIND: FrameKind = FrameKind::Rects;
}

/// Why a frame could not be read or written. The decoder never panics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Fewer bytes than the header or the lengths it states.
    Truncated,
    BadMagic,
    UnsupportedVersion(u16),
    UnknownKind(u16),
    /// The frame is valid but of another kind than asked for.
    WrongKind {
        expected: FrameKind,
        found: FrameKind,
    },
    /// Bytes remain after the stated payload.
    TrailingBytes,
    /// The metadata is not valid JSON for its type.
    BadMeta(String),
    /// The payload does not follow its kind's layout.
    BadPayload(&'static str),
    /// A length does not fit its field.
    TooLarge,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Truncated => f.write_str("frame is truncated"),
            FrameError::BadMagic => f.write_str("not a frame: wrong magic"),
            FrameError::UnsupportedVersion(v) => write!(f, "unsupported frame version {v}"),
            FrameError::UnknownKind(k) => write!(f, "unknown frame kind {k}"),
            FrameError::WrongKind { expected, found } => {
                write!(f, "expected a {expected:?} frame, found {found:?}")
            }
            FrameError::TrailingBytes => f.write_str("bytes after the payload"),
            FrameError::BadMeta(e) => write!(f, "bad frame metadata: {e}"),
            FrameError::BadPayload(e) => write!(f, "bad frame payload: {e}"),
            FrameError::TooLarge => f.write_str("frame part exceeds 4 GiB"),
        }
    }
}

impl std::error::Error for FrameError {}

/// A decoded frame: typed metadata and the raw payload.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame<M> {
    pub meta: M,
    pub payload: Vec<u8>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// A frame split into its parts, borrowing the input. Every length has been
/// checked against the buffer.
#[derive(Clone, Copy, Debug)]
pub struct RawFrame<'a> {
    pub kind: FrameKind,
    pub meta: &'a [u8],
    pub payload: &'a [u8],
}

impl<'a> RawFrame<'a> {
    /// Splits `bytes`; refuses anything that is not exactly one frame.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FrameError> {
        if bytes.len() < HEADER_LEN {
            return Err(FrameError::Truncated);
        }
        if bytes[0..4] != MAGIC {
            return Err(FrameError::BadMagic);
        }
        let version = u16_at(bytes, 4);
        if version != VERSION {
            return Err(FrameError::UnsupportedVersion(version));
        }
        let kind_raw = u16_at(bytes, 6);
        let kind = FrameKind::from_u16(kind_raw).ok_or(FrameError::UnknownKind(kind_raw))?;
        let m = u32_at(bytes, 8) as usize;
        let p = u32_at(bytes, 12) as usize;
        let rest = &bytes[HEADER_LEN..];
        // `m + p` cannot overflow on a 64-bit target and is checked on 32-bit.
        let total = m.checked_add(p).ok_or(FrameError::Truncated)?;
        match rest.len().cmp(&total) {
            std::cmp::Ordering::Less => Err(FrameError::Truncated),
            std::cmp::Ordering::Greater => Err(FrameError::TrailingBytes),
            std::cmp::Ordering::Equal => Ok(RawFrame {
                kind,
                meta: &rest[..m],
                payload: &rest[m..],
            }),
        }
    }
}

impl<M: FrameMeta> Frame<M> {
    pub fn new(meta: M, payload: Vec<u8>) -> Self {
        Frame { meta, payload }
    }

    /// The frame as bytes. Fails only if a part exceeds 4 GiB.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        let meta =
            serde_json::to_vec(&self.meta).map_err(|e| FrameError::BadMeta(e.to_string()))?;
        let m = u32::try_from(meta.len()).map_err(|_| FrameError::TooLarge)?;
        let p = u32::try_from(self.payload.len()).map_err(|_| FrameError::TooLarge)?;
        let mut out = Vec::with_capacity(HEADER_LEN + meta.len() + self.payload.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(M::KIND as u16).to_le_bytes());
        out.extend_from_slice(&m.to_le_bytes());
        out.extend_from_slice(&p.to_le_bytes());
        out.extend_from_slice(&meta);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    /// Reads one frame of this metadata's kind.
    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        let raw = RawFrame::parse(bytes)?;
        if raw.kind != M::KIND {
            return Err(FrameError::WrongKind {
                expected: M::KIND,
                found: raw.kind,
            });
        }
        let meta =
            serde_json::from_slice(raw.meta).map_err(|e| FrameError::BadMeta(e.to_string()))?;
        Ok(Frame {
            meta,
            payload: raw.payload.to_vec(),
        })
    }
}

/// One row of a `NodeList`.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeRow {
    /// The core node id, raw. The page formats it as 16 hex digits.
    pub id: u64,
    pub kind: crate::NodeKind,
    /// Bits whose meaning the command defining the list states.
    pub flags: u8,
    /// A number to show or sort by; its unit is `NodeListMeta::value_unit`.
    pub value: f32,
    /// Display name. Repository text: insert as text, never as HTML.
    pub name: String,
}

/// Encodes a `NodeList` frame. A name longer than 65,535 bytes is cut at a
/// character boundary.
pub fn encode_node_list(meta: &NodeListMeta, rows: &[NodeRow]) -> Result<Vec<u8>, FrameError> {
    let count = u32::try_from(rows.len()).map_err(|_| FrameError::TooLarge)?;
    let names: usize = rows
        .iter()
        .map(|r| 2 + r.name.len().min(u16::MAX as usize))
        .sum();
    let mut payload = Vec::with_capacity(4 + rows.len() * ROW_LEN + names);
    payload.extend_from_slice(&count.to_le_bytes());
    for r in rows {
        payload.extend_from_slice(&r.id.to_le_bytes());
        payload.push(atlas_core::NodeKind::from(r.kind).value());
        payload.push(r.flags);
        payload.extend_from_slice(&[0, 0]);
        payload.extend_from_slice(&r.value.to_le_bytes());
    }
    for r in rows {
        let mut end = r.name.len().min(u16::MAX as usize);
        while !r.name.is_char_boundary(end) {
            end -= 1;
        }
        payload.extend_from_slice(&(end as u16).to_le_bytes());
        payload.extend_from_slice(&r.name.as_bytes()[..end]);
    }
    Frame::new(meta.clone(), payload).encode()
}

/// Decodes a `NodeList` frame.
pub fn decode_node_list(bytes: &[u8]) -> Result<(NodeListMeta, Vec<NodeRow>), FrameError> {
    let frame = Frame::<NodeListMeta>::decode(bytes)?;
    let p = &frame.payload;
    let bad = FrameError::BadPayload;
    if p.len() < 4 {
        return Err(bad("no row count"));
    }
    let n = u32_at(p, 0) as usize;
    let rows_end = n
        .checked_mul(ROW_LEN)
        .and_then(|r| r.checked_add(4))
        .filter(|&e| e <= p.len())
        .ok_or(bad("rows exceed the payload"))?;
    let mut rows = Vec::with_capacity(n);
    let mut at = rows_end;
    for i in 0..n {
        let r = 4 + i * ROW_LEN;
        let kind = atlas_core::NodeKind::from_value(p[r + 8]).ok_or(bad("unknown node kind"))?;
        let id = u64::from_le_bytes(p[r..r + 8].try_into().unwrap());
        let value = f32::from_le_bytes(p[r + 12..r + 16].try_into().unwrap());
        if p.len() < at + 2 {
            return Err(bad("names exceed the payload"));
        }
        let len = u16_at(p, at) as usize;
        at += 2;
        let name = p.get(at..at + len).ok_or(bad("names exceed the payload"))?;
        let name = std::str::from_utf8(name).map_err(|_| bad("name is not UTF-8"))?;
        at += len;
        rows.push(NodeRow {
            id,
            kind: kind.into(),
            flags: p[r + 9],
            value,
            name: name.to_owned(),
        });
    }
    if at != p.len() {
        return Err(bad("bytes after the last name"));
    }
    Ok((frame.meta, rows))
}

/// One row of a `Spans` frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpanRow {
    /// Editor offset (UTF-16 units) of the first unit.
    pub start: u32,
    /// Editor offset just past the last unit.
    pub end: u32,
    pub class: u8,
}

/// Encodes a `Spans` frame; `meta.count` is set from `rows`.
pub fn encode_spans(meta: &SpansMeta, rows: &[SpanRow]) -> Result<Vec<u8>, FrameError> {
    let mut meta = meta.clone();
    meta.count = u32::try_from(rows.len()).map_err(|_| FrameError::TooLarge)?;
    let mut payload = Vec::with_capacity(rows.len() * SPAN_LEN);
    for r in rows {
        payload.extend_from_slice(&r.start.to_le_bytes());
        payload.extend_from_slice(&r.end.to_le_bytes());
        payload.extend_from_slice(&[r.class, 0, 0, 0]);
    }
    Frame::new(meta, payload).encode()
}

/// Decodes a `Spans` frame.
pub fn decode_spans(bytes: &[u8]) -> Result<(SpansMeta, Vec<SpanRow>), FrameError> {
    let frame = Frame::<SpansMeta>::decode(bytes)?;
    let p = &frame.payload;
    let bad = FrameError::BadPayload;
    if (frame.meta.count as usize).checked_mul(SPAN_LEN) != Some(p.len()) {
        return Err(bad("payload length does not match the row count"));
    }
    let rows = (0..frame.meta.count as usize)
        .map(|i| {
            let c = &p[i * SPAN_LEN..];
            SpanRow {
                start: u32_at(c, 0),
                end: u32_at(c, 4),
                class: c[8],
            }
        })
        .collect();
    Ok((frame.meta, rows))
}

/// One row of a `Rects` frame, in cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectRow {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub category: u16,
    /// 0 for a region, 1 for a district.
    pub kind: u8,
}

/// Encodes a `Rects` frame; `meta.count` is set from `rows`.
pub fn encode_rects(meta: &MinimapMeta, rows: &[RectRow]) -> Result<Vec<u8>, FrameError> {
    let mut meta = meta.clone();
    meta.count = u32::try_from(rows.len()).map_err(|_| FrameError::TooLarge)?;
    let mut payload = Vec::with_capacity(rows.len() * RECT_LEN);
    for r in rows {
        for v in [r.x, r.y, r.w, r.h] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&r.category.to_le_bytes());
        payload.extend_from_slice(&[r.kind, 0]);
    }
    Frame::new(meta, payload).encode()
}

/// Decodes a `Rects` frame.
pub fn decode_rects(bytes: &[u8]) -> Result<(MinimapMeta, Vec<RectRow>), FrameError> {
    let frame = Frame::<MinimapMeta>::decode(bytes)?;
    let p = &frame.payload;
    if (frame.meta.count as usize).checked_mul(RECT_LEN) != Some(p.len()) {
        return Err(FrameError::BadPayload(
            "payload length does not match the row count",
        ));
    }
    let f = |c: &[u8], at: usize| f32::from_le_bytes(c[at..at + 4].try_into().unwrap());
    let rows = (0..frame.meta.count as usize)
        .map(|i| {
            let c = &p[i * RECT_LEN..];
            RectRow {
                x: f(c, 0),
                y: f(c, 4),
                w: f(c, 8),
                h: f(c, 12),
                category: u16_at(c, 16),
                kind: c[18],
            }
        })
        .collect();
    Ok((frame.meta, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> BytesMeta {
        BytesMeta {
            media_type: "text/utf-8".into(),
        }
    }

    #[test]
    fn round_trips_empty_and_5_mb() {
        for len in [0usize, 1, 5 * 1024 * 1024] {
            let payload: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let bytes = Frame::new(meta(), payload.clone()).encode().unwrap();
            let back = Frame::<BytesMeta>::decode(&bytes).unwrap();
            assert_eq!(back, Frame::new(meta(), payload));
        }
    }

    #[test]
    fn header_layout() {
        let bytes = Frame::new(meta(), vec![9, 8, 7]).encode().unwrap();
        assert_eq!(&bytes[0..4], b"ATLF");
        assert_eq!(&bytes[4..8], [1, 0, 1, 0]);
        let m = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        assert_eq!(&bytes[12..16], [3, 0, 0, 0]);
        assert_eq!(bytes.len(), 16 + m + 3);
        assert_eq!(&bytes[bytes.len() - 3..], [9, 8, 7]);
    }

    #[test]
    fn decode_refuses_bad_input_without_panicking() {
        let good = Frame::new(meta(), vec![1, 2, 3, 4]).encode().unwrap();
        // Every truncation.
        for cut in 0..good.len() {
            assert!(Frame::<BytesMeta>::decode(&good[..cut]).is_err(), "{cut}");
        }
        let mut b = good.clone();
        b[0] = b'X';
        assert_eq!(Frame::<BytesMeta>::decode(&b), Err(FrameError::BadMagic));
        let mut b = good.clone();
        b[4] = 2;
        assert_eq!(
            Frame::<BytesMeta>::decode(&b),
            Err(FrameError::UnsupportedVersion(2))
        );
        let mut b = good.clone();
        b[6] = 99;
        assert_eq!(
            Frame::<BytesMeta>::decode(&b),
            Err(FrameError::UnknownKind(99))
        );
        let mut b = good.clone();
        b[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Frame::<BytesMeta>::decode(&b), Err(FrameError::Truncated));
        let mut b = good.clone();
        b[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        b[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Frame::<BytesMeta>::decode(&b), Err(FrameError::Truncated));
        let mut b = good.clone();
        b.push(0);
        assert_eq!(
            Frame::<BytesMeta>::decode(&b),
            Err(FrameError::TrailingBytes)
        );
        assert!(matches!(
            Frame::<NodeListMeta>::decode(&good),
            Err(FrameError::WrongKind { .. })
        ));
        // Metadata that is not JSON of the type.
        let mut b = good;
        b[16] = b'!';
        assert!(matches!(
            Frame::<BytesMeta>::decode(&b),
            Err(FrameError::BadMeta(_))
        ));
    }

    pub fn rows(n: usize) -> Vec<NodeRow> {
        (0..n)
            .map(|i| NodeRow {
                id: (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | (1 << 63),
                kind: atlas_core::NodeKind::from_value((i % 8) as u8)
                    .unwrap()
                    .into(),
                flags: (i % 256) as u8,
                value: i as f32 * 0.5,
                name: format!("файл-{i}-日本"),
            })
            .collect()
    }

    #[test]
    fn node_list_round_trips() {
        let meta = NodeListMeta {
            total: 5000,
            value_unit: "lines".into(),
        };
        for n in [0, 1, 1000] {
            let r = rows(n);
            let bytes = encode_node_list(&meta, &r).unwrap();
            assert_eq!(decode_node_list(&bytes).unwrap(), (meta.clone(), r));
        }
    }

    #[test]
    fn node_list_cuts_long_names_on_a_character_boundary() {
        let mut r = rows(1);
        r[0].name = "é".repeat(40_000);
        let bytes = encode_node_list(&NodeListMeta::default(), &r).unwrap();
        let (_, back) = decode_node_list(&bytes).unwrap();
        assert_eq!(back[0].name.len(), 65_534);
    }

    #[test]
    fn node_list_decode_refuses_bad_payloads() {
        let meta = NodeListMeta::default();
        let good = encode_node_list(&meta, &rows(3)).unwrap();
        let payload_start =
            good.len() - Frame::<NodeListMeta>::decode(&good).unwrap().payload.len();
        let rebuild = |p: Vec<u8>| Frame::new(meta.clone(), p).encode().unwrap();
        let payload = good[payload_start..].to_vec();
        for cut in 0..payload.len() {
            assert!(
                decode_node_list(&rebuild(payload[..cut].to_vec())).is_err(),
                "{cut}"
            );
        }
        let mut huge = payload.clone();
        huge[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_node_list(&rebuild(huge)).is_err());
        let mut kind = payload.clone();
        kind[4 + 8] = 200;
        assert!(decode_node_list(&rebuild(kind)).is_err());
        let mut extra = payload;
        extra.push(0);
        assert!(decode_node_list(&rebuild(extra)).is_err());
    }

    #[test]
    fn spans_round_trip_and_refuse_bad_payloads() {
        let meta = SpansMeta {
            count: 0,
            skipped: None,
            class_names: vec!["keyword".into(), "string".into()],
        };
        let rows: Vec<SpanRow> = (0..50)
            .map(|i| SpanRow {
                start: i * 10,
                end: i * 10 + 3,
                class: (i % 2) as u8,
            })
            .collect();
        let bytes = encode_spans(&meta, &rows).unwrap();
        let (m, back) = decode_spans(&bytes).unwrap();
        assert_eq!(back, rows);
        assert_eq!(m.count, 50);
        assert_eq!(m.class_names, meta.class_names);
        // A count that disagrees with the payload.
        let wrong = SpansMeta {
            count: 3,
            ..meta.clone()
        };
        let raw = Frame::new(wrong, vec![0; 12 * 2]).encode().unwrap();
        assert!(decode_spans(&raw).is_err());
        let empty = encode_spans(&meta, &[]).unwrap();
        assert_eq!(decode_spans(&empty).unwrap().1, vec![]);
    }
}
