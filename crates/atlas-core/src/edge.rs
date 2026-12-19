//! Edge kinds (SDD 6.1) and confidence levels (SDD 6.2).

use crate::macros::numbered_enum;

numbered_enum! {
    /// Kind of connection between two nodes (SDD 6.1). Reads and writes,
    /// sends and receives are two values each.
    #[serde(rename_all = "snake_case")]
    pub enum EdgeKind: u8 {
        Imports = 0,
        Calls = 1,
        UsesType = 2,
        Inherits = 3,
        Reads = 4,
        Writes = 5,
        Sends = 6,
        Receives = 7,
        Loads = 8,
        ConfiguredBy = 9,
        Tests = 10,
        Generates = 11,
        ChangesWith = 12,
    }
}

impl EdgeKind {
    /// Dependency edges: imports, calls, uses type, inherits (SDD 6.1).
    /// Reach, blast radius, cycles and unused code use only these.
    pub const fn is_dependency(self) -> bool {
        matches!(
            self,
            EdgeKind::Imports | EdgeKind::Calls | EdgeKind::UsesType | EdgeKind::Inherits
        )
    }
}

numbered_enum! {
    /// How sure Atlas is of an edge (SDD 6.2). Ordered: `Possible` is the
    /// lowest, `Exact` the highest.
    #[serde(rename_all = "snake_case")]
    pub enum Confidence: u8 {
        /// Several candidates, dynamic dispatch, reflection.
        Possible = 0,
        /// A unique name match, or an adapter rule.
        Likely = 1,
        /// Atlas followed imports and scopes to one definition.
        Resolved = 2,
        /// From an imported SCIP index.
        Exact = 3,
    }
}

/// One candidate at a Calls site in the owning file. Unknown positions
/// (line zero or no byte column) carry no within-line order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CallRow {
    pub src: crate::NodeId,
    pub line: u32,
    pub column: Option<u32>,
    pub dst: crate::NodeId,
    pub confidence: Confidence,
    /// Only for ambiguous SCIP lines. Keeps the legacy edge's owner for
    /// replacement, while the actual evidence names only the file.
    pub projected_src: Option<crate::NodeId>,
}

impl CallRow {
    /// Owner of the legacy line projection when replacing or removing links.
    pub fn edge_source(&self) -> crate::NodeId {
        self.projected_src.unwrap_or(self.src)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_kind_values_are_pinned() {
        let pinned = [
            (EdgeKind::Imports, 0),
            (EdgeKind::Calls, 1),
            (EdgeKind::UsesType, 2),
            (EdgeKind::Inherits, 3),
            (EdgeKind::Reads, 4),
            (EdgeKind::Writes, 5),
            (EdgeKind::Sends, 6),
            (EdgeKind::Receives, 7),
            (EdgeKind::Loads, 8),
            (EdgeKind::ConfiguredBy, 9),
            (EdgeKind::Tests, 10),
            (EdgeKind::Generates, 11),
            (EdgeKind::ChangesWith, 12),
        ];
        assert_eq!(EdgeKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(EdgeKind::from_value(v), Some(k));
        }
        assert_eq!(EdgeKind::from_value(13), None);
    }

    #[test]
    fn dependency_edges_are_the_first_four() {
        let deps: Vec<_> = EdgeKind::ALL
            .into_iter()
            .filter(|k| k.is_dependency())
            .collect();
        assert_eq!(
            deps,
            [
                EdgeKind::Imports,
                EdgeKind::Calls,
                EdgeKind::UsesType,
                EdgeKind::Inherits
            ]
        );
    }

    #[test]
    fn confidence_values_are_pinned_and_ordered() {
        let pinned = [
            (Confidence::Possible, 0),
            (Confidence::Likely, 1),
            (Confidence::Resolved, 2),
            (Confidence::Exact, 3),
        ];
        assert_eq!(Confidence::ALL, pinned.map(|(c, _)| c));
        for (c, v) in pinned {
            assert_eq!(c.value(), v);
            assert_eq!(Confidence::from_value(v), Some(c));
        }
        assert_eq!(Confidence::from_value(4), None);
        assert!(Confidence::Possible < Confidence::Likely);
        assert!(Confidence::Likely < Confidence::Resolved);
        assert!(Confidence::Resolved < Confidence::Exact);
    }

    #[test]
    fn serde_round_trip() {
        for k in EdgeKind::ALL {
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<EdgeKind>(&j).unwrap(), k);
        }
        for c in Confidence::ALL {
            let j = serde_json::to_string(&c).unwrap();
            assert_eq!(serde_json::from_str::<Confidence>(&j).unwrap(), c);
        }
        assert_eq!(
            serde_json::to_string(&EdgeKind::ConfiguredBy).unwrap(),
            "\"configured_by\""
        );
    }
}
