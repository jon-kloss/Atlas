//! Node ids (SDD 5.1).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use twox_hash::XxHash3_64;

use crate::{AtlasError, NodeKind, RepoPath, Result};

/// A 64-bit node id: the xxHash3 of the node's repository-relative path,
/// qualified name and kind, assigned once when the node is first seen and
/// then stored, never recomputed (SDD 5.1).
///
/// Serialised as 16 lower-case hex digits in human-readable formats such as
/// JSON (a JavaScript number cannot hold every `u64`), and as a `u64` in
/// binary formats.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);

impl NodeId {
    /// The id for a node first seen with these values. The hash input is the
    /// path bytes, a zero byte, the qualified name in UTF-8, a zero byte and
    /// the kind's number, hashed with xxHash3-64 and seed 0. It does not
    /// depend on the operating system.
    ///
    /// Qualified names should not contain NUL: such a name could produce the
    /// same input as a salted id.
    pub fn derive(path: &RepoPath, qualified_name: &str, kind: NodeKind) -> NodeId {
        NodeId(XxHash3_64::oneshot(&hash_input(
            path,
            qualified_name,
            kind,
            None,
        )))
    }

    /// As [`NodeId::derive`], with `salt` appended as 4 little-endian bytes.
    /// Used to pick another id when the first one is already taken.
    pub fn derive_salted(
        path: &RepoPath,
        qualified_name: &str,
        kind: NodeKind,
        salt: u32,
    ) -> NodeId {
        NodeId(XxHash3_64::oneshot(&hash_input(
            path,
            qualified_name,
            kind,
            Some(salt),
        )))
    }

    /// The same 64 bits as a signed integer, for SQLite.
    pub const fn as_i64(self) -> i64 {
        self.0 as i64
    }

    /// The inverse of [`NodeId::as_i64`].
    pub const fn from_i64(v: i64) -> NodeId {
        NodeId(v as u64)
    }
}

fn hash_input(path: &RepoPath, name: &str, kind: NodeKind, salt: Option<u32>) -> Vec<u8> {
    let p = path.as_bytes();
    let mut buf = Vec::with_capacity(p.len() + name.len() + 7);
    buf.extend_from_slice(p);
    buf.push(0);
    buf.extend_from_slice(name.as_bytes());
    buf.push(0);
    buf.push(kind.value());
    if let Some(s) = salt {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

impl fmt::Debug for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeId({self})")
    }
}

impl FromStr for NodeId {
    type Err = AtlasError;

    /// Exactly 16 lower-case hex digits, the form `Display` writes.
    fn from_str(s: &str) -> Result<NodeId> {
        if s.len() != 16 || !s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(AtlasError::Invalid(format!(
                "node id {s:?} is not 16 lower-case hex digits"
            )));
        }
        u64::from_str_radix(s, 16)
            .map(NodeId)
            .map_err(|e| AtlasError::Invalid(format!("node id {s:?}: {e}")))
    }
}

impl Serialize for NodeId {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            s.collect_str(self)
        } else {
            s.serialize_u64(self.0)
        }
    }
}

impl<'de> Deserialize<'de> for NodeId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<NodeId, D::Error> {
        if d.is_human_readable() {
            let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
            s.parse().map_err(serde::de::Error::custom)
        } else {
            u64::deserialize(d).map(NodeId)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> RepoPath {
        RepoPath::try_from(s).unwrap()
    }

    /// Fixed vectors. CI runs these on Linux, macOS and Windows; a change
    /// here changes every stored id and is a schema change.
    #[test]
    fn derive_vectors() {
        let cases: [(&str, &str, NodeKind, u64); 7] = [
            ("", "", NodeKind::Region, 0xeb5d_658b_b22f_286b),
            ("src/lib.rs", "", NodeKind::File, 0xbc79_21b3_b355_dd4f),
            (
                "src/lib.rs",
                "atlas_core::NodeId::derive",
                NodeKind::Symbol,
                0xf119_4d3b_401b_8162,
            ),
            ("src", "", NodeKind::Module, 0xa6bb_62e6_e431_a727),
            (
                "docs/caf\u{e9}/\u{65e5}\u{672c}.md",
                "",
                NodeKind::File,
                0x5711_0c38_4131_7941,
            ),
            (
                "api/routes.py",
                "GET /users/{id}",
                NodeKind::Entry,
                0x623b_9dd2_49a4_73a5,
            ),
            ("", "npm:react", NodeKind::External, 0x113f_c2cf_6e52_b977),
        ];
        for (path, name, kind, want) in cases {
            let got = NodeId::derive(&p(path), name, kind);
            assert_eq!(got, NodeId(want), "{path:?} {name:?} {kind:?}: got {got}");
        }
        assert_eq!(
            NodeId::derive_salted(&p("src/lib.rs"), "main", NodeKind::Symbol, 1),
            NodeId(0xd6e2_489a_53b4_b74b)
        );
    }

    /// An input over 240 bytes takes xxHash3's long-input path, which has
    /// SIMD variants on some targets.
    #[test]
    fn derive_long_input_vector() {
        let path = RepoPath::from_bytes(b"a/".repeat(150)[..299].to_vec()).unwrap();
        assert_eq!(
            NodeId::derive(&path, &"q".repeat(300), NodeKind::Symbol),
            NodeId(0x8b61_0929_5d3c_0005)
        );
    }

    /// The hash itself against the published XXH3-64 value for the empty
    /// input, seed 0.
    #[test]
    fn xxh3_reference_value() {
        assert_eq!(XxHash3_64::oneshot(b""), 0x2d06_8005_38d3_94c2);
    }

    #[test]
    fn derive_matches_spelled_out_input() {
        let mut input = b"a/b.rs".to_vec();
        input.extend_from_slice(b"\0f\0");
        input.push(4);
        assert_eq!(
            NodeId::derive(&p("a/b.rs"), "f", NodeKind::Symbol).0,
            XxHash3_64::oneshot(&input)
        );
        input.extend_from_slice(&7u32.to_le_bytes());
        assert_eq!(
            NodeId::derive_salted(&p("a/b.rs"), "f", NodeKind::Symbol, 7).0,
            XxHash3_64::oneshot(&input)
        );
    }

    #[test]
    fn every_input_matters() {
        let base = NodeId::derive(&p("a"), "x", NodeKind::Symbol);
        assert_ne!(base, NodeId::derive(&p("b"), "x", NodeKind::Symbol));
        assert_ne!(base, NodeId::derive(&p("a"), "y", NodeKind::Symbol));
        assert_ne!(base, NodeId::derive(&p("a"), "x", NodeKind::Entry));
        assert_ne!(
            base,
            NodeId::derive_salted(&p("a"), "x", NodeKind::Symbol, 0)
        );
        assert_ne!(
            NodeId::derive_salted(&p("a"), "x", NodeKind::Symbol, 1),
            NodeId::derive_salted(&p("a"), "x", NodeKind::Symbol, 2)
        );
        // The separator keeps path and name apart.
        assert_ne!(
            NodeId::derive(&p("ab"), "", NodeKind::File),
            NodeId::derive(&p("a"), "b", NodeKind::File)
        );
    }

    #[test]
    fn i64_bit_cast() {
        for v in [0, 1, u64::MAX, 1 << 63, 0x0123_4567_89ab_cdef] {
            let id = NodeId(v);
            assert_eq!(NodeId::from_i64(id.as_i64()), id);
        }
        assert_eq!(NodeId(u64::MAX).as_i64(), -1);
        assert_eq!(NodeId(1 << 63).as_i64(), i64::MIN);
    }

    #[test]
    fn display_and_parse() {
        let id = NodeId(0x00ab_cdef_0123_4567);
        assert_eq!(id.to_string(), "00abcdef01234567");
        assert_eq!(format!("{id:?}"), "NodeId(00abcdef01234567)");
        assert_eq!("00abcdef01234567".parse::<NodeId>().unwrap(), id);
        for bad in [
            "00ABCDEF01234567",
            "",
            "abc",
            "00abcdef012345678",
            "+0abcdef01234567",
            "00abcdef0123456g",
        ] {
            assert!(bad.parse::<NodeId>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn serde_human_readable_form() {
        // Above 2^53: a JavaScript number would lose the low bits.
        let id = NodeId((1 << 53) + 1);
        let j = serde_json::to_string(&id).unwrap();
        assert_eq!(j, "\"0020000000000001\"");
        assert_eq!(serde_json::from_str::<NodeId>(&j).unwrap(), id);
        let id = NodeId(u64::MAX - 1);
        let j = serde_json::to_string(&id).unwrap();
        assert_eq!(j, "\"fffffffffffffffe\"");
        assert_eq!(serde_json::from_str::<NodeId>(&j).unwrap(), id);
        for bad in [
            "18446744073709551614",
            "\"FFFFFFFFFFFFFFFE\"",
            "\"fffe\"",
            "\" fffffffffffffffe\"",
        ] {
            assert!(serde_json::from_str::<NodeId>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn serde_both_forms_through_tokens() {
        use serde_test::{Configure, Token, assert_de_tokens_error, assert_tokens};
        let id = NodeId((1 << 53) + 1);
        assert_tokens(&id.readable(), &[Token::Str("0020000000000001")]);
        assert_tokens(&id.compact(), &[Token::U64((1 << 53) + 1)]);
        assert_de_tokens_error::<serde_test::Readable<NodeId>>(
            &[Token::Str("0020000000000ABC")],
            "invalid: node id \"0020000000000ABC\" is not 16 lower-case hex digits",
        );
    }
}
