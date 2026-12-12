//! Node flags (SDD 18.4 `node.flags`).

use std::fmt;
use std::ops::{BitAnd, BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

/// A set of node flags. Bits 0 to 5 are the flags named in SDD 18.4; bits
/// from 8 up are defined by Atlas for the badges of SDD 17.3 and 21. Unknown
/// bits are kept as they are.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NodeFlags(pub u32);

impl NodeFlags {
    pub const EMPTY: NodeFlags = NodeFlags(0);

    pub const TEST: NodeFlags = NodeFlags(1 << 0);
    pub const GENERATED: NodeFlags = NodeFlags(1 << 1);
    pub const VENDORED: NodeFlags = NodeFlags(1 << 2);
    pub const EXPORTED: NodeFlags = NodeFlags(1 << 3);
    pub const ENTRY_POINT: NodeFlags = NodeFlags(1 << 4);
    pub const DEPLOYABLE: NodeFlags = NodeFlags(1 << 5);

    pub const SYMLINK: NodeFlags = NodeFlags(1 << 8);
    pub const LFS_POINTER: NodeFlags = NodeFlags(1 << 9);
    pub const MINIFIED: NodeFlags = NodeFlags(1 << 10);
    /// Over 50,000 lines (SDD 21).
    pub const VERY_LARGE: NodeFlags = NodeFlags(1 << 11);
    /// Listed but not parsed, for example over the size limit.
    pub const NOT_PARSED: NodeFlags = NodeFlags(1 << 12);
    /// No grammar for the language (SDD 21 "structure only" badge).
    pub const STRUCTURE_ONLY: NodeFlags = NodeFlags(1 << 13);
    /// The parser recovered from syntax errors.
    pub const PARSE_ERRORS: NodeFlags = NodeFlags(1 << 14);
    /// The file was found by walking through a followed folder link, so the
    /// same file also exists at its real path. `SYMLINK` keeps meaning that
    /// the entry is itself a link.
    pub const VIA_LINK: NodeFlags = NodeFlags(1 << 15);

    /// Every named flag with its name, in bit order.
    pub const NAMED: [(NodeFlags, &'static str); 14] = [
        (NodeFlags::TEST, "TEST"),
        (NodeFlags::GENERATED, "GENERATED"),
        (NodeFlags::VENDORED, "VENDORED"),
        (NodeFlags::EXPORTED, "EXPORTED"),
        (NodeFlags::ENTRY_POINT, "ENTRY_POINT"),
        (NodeFlags::DEPLOYABLE, "DEPLOYABLE"),
        (NodeFlags::SYMLINK, "SYMLINK"),
        (NodeFlags::LFS_POINTER, "LFS_POINTER"),
        (NodeFlags::MINIFIED, "MINIFIED"),
        (NodeFlags::VERY_LARGE, "VERY_LARGE"),
        (NodeFlags::NOT_PARSED, "NOT_PARSED"),
        (NodeFlags::STRUCTURE_ONLY, "STRUCTURE_ONLY"),
        (NodeFlags::PARSE_ERRORS, "PARSE_ERRORS"),
        (NodeFlags::VIA_LINK, "VIA_LINK"),
    ];

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True if every bit of `other` is set.
    pub const fn contains(self, other: NodeFlags) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: NodeFlags) -> NodeFlags {
        NodeFlags(self.0 | other.0)
    }

    pub fn insert(&mut self, other: NodeFlags) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: NodeFlags) {
        self.0 &= !other.0;
    }

    pub fn set(&mut self, other: NodeFlags, on: bool) {
        if on {
            self.insert(other)
        } else {
            self.remove(other)
        }
    }
}

impl BitOr for NodeFlags {
    type Output = NodeFlags;
    fn bitor(self, rhs: NodeFlags) -> NodeFlags {
        self.union(rhs)
    }
}

impl BitOrAssign for NodeFlags {
    fn bitor_assign(&mut self, rhs: NodeFlags) {
        self.insert(rhs);
    }
}

impl BitAnd for NodeFlags {
    type Output = NodeFlags;
    fn bitand(self, rhs: NodeFlags) -> NodeFlags {
        NodeFlags(self.0 & rhs.0)
    }
}

impl fmt::Debug for NodeFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NodeFlags(")?;
        let mut rest = self.0;
        let mut first = true;
        for (flag, name) in NodeFlags::NAMED {
            if self.contains(flag) {
                write!(f, "{}{name}", if first { "" } else { " | " })?;
                rest &= !flag.0;
                first = false;
            }
        }
        if rest != 0 || first {
            write!(f, "{}{rest:#x}", if first { "" } else { " | " })?;
        }
        write!(f, ")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_pinned() {
        let pinned = [
            (NodeFlags::TEST, 0x1),
            (NodeFlags::GENERATED, 0x2),
            (NodeFlags::VENDORED, 0x4),
            (NodeFlags::EXPORTED, 0x8),
            (NodeFlags::ENTRY_POINT, 0x10),
            (NodeFlags::DEPLOYABLE, 0x20),
            (NodeFlags::SYMLINK, 0x100),
            (NodeFlags::LFS_POINTER, 0x200),
            (NodeFlags::MINIFIED, 0x400),
            (NodeFlags::VERY_LARGE, 0x800),
            (NodeFlags::NOT_PARSED, 0x1000),
            (NodeFlags::STRUCTURE_ONLY, 0x2000),
            (NodeFlags::PARSE_ERRORS, 0x4000),
            (NodeFlags::VIA_LINK, 0x8000),
        ];
        assert_eq!(NodeFlags::NAMED.map(|(f, _)| f), pinned.map(|(f, _)| f));
        for (f, v) in pinned {
            assert_eq!(f.bits(), v);
        }
    }

    #[test]
    fn set_operations() {
        let mut f = NodeFlags::TEST | NodeFlags::GENERATED;
        assert!(f.contains(NodeFlags::TEST));
        assert!(f.contains(NodeFlags::TEST | NodeFlags::GENERATED));
        assert!(!f.contains(NodeFlags::VENDORED));
        f |= NodeFlags::PARSE_ERRORS;
        f.remove(NodeFlags::TEST);
        assert_eq!(f, NodeFlags::GENERATED | NodeFlags::PARSE_ERRORS);
        f.set(NodeFlags::TEST, true);
        f.set(NodeFlags::GENERATED, false);
        assert_eq!(f & NodeFlags::TEST, NodeFlags::TEST);
        assert_eq!(f.bits(), 0x4001);
        assert!(NodeFlags::EMPTY.is_empty());
        assert!(NodeFlags::EMPTY.contains(NodeFlags::EMPTY));
    }

    #[test]
    fn debug_names_bits_and_keeps_unknown() {
        assert_eq!(format!("{:?}", NodeFlags::EMPTY), "NodeFlags(0x0)");
        assert_eq!(
            format!("{:?}", NodeFlags::TEST | NodeFlags::SYMLINK),
            "NodeFlags(TEST | SYMLINK)"
        );
        assert_eq!(
            format!("{:?}", NodeFlags(0x1 | 0x8000_0000)),
            "NodeFlags(TEST | 0x80000000)"
        );
    }

    #[test]
    fn serde_round_trip() {
        let f = NodeFlags::EXPORTED | NodeFlags::VERY_LARGE | NodeFlags(1 << 31);
        let j = serde_json::to_string(&f).unwrap();
        assert_eq!(j, (0x8000_0808u32).to_string());
        assert_eq!(serde_json::from_str::<NodeFlags>(&j).unwrap(), f);
    }
}
