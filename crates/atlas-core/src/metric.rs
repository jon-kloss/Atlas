//! Metric keys (SDD 18.4 `metric.key`).

use crate::macros::numbered_enum;

numbered_enum! {
    /// What a `metric` row measures. Zero is unused. Values below 100 are
    /// facts of one file; from 100 up are the graph and history metrics of
    /// M2 (lenses).
    #[serde(rename_all = "snake_case")]
    pub enum MetricKey: u16 {
        /// Non-blank, non-comment lines (SDD 4.1 footprint for text files).
        Loc = 1,
        /// File size in bytes (footprint for assets).
        Bytes = 2,
        /// All lines, blank and comment lines included.
        TotalLines = 3,
        /// Time of the first commit that added the file, Unix seconds.
        FirstCommitTime = 4,
        SymbolCount = 5,
        ParseErrorCount = 6,
        /// Line of the first parse error, 1-based.
        FirstErrorLine = 7,
        /// Cyclomatic complexity of a function or method (a symbol node):
        /// 1 plus its decision points (SDD 9). Absent for other symbols.
        Complexity = 8,
        /// Cyclomatic complexity of a file: its functions' complexities plus
        /// the decision points outside any function. Absent for a language
        /// that is not measured.
        FileComplexity = 9,
        /// Number of exported symbols the file declares (SDD 9, Public API
        /// lens). 0 for a parsed file with none.
        ExportedCount = 10,
        /// Complexity of the file's most complex function or method (SDD 9,
        /// Complexity lens height). Absent when the file has none measured.
        MaxComplexity = 11,
        /// Nodes reachable through dependency edges (SDD 9.1, Structure lens).
        Reach = 100,
        /// Distinct nodes with a dependency edge into this one.
        FanIn = 101,
        /// Distinct nodes this one has a dependency edge to.
        FanOut = 102,
        /// Size of the dependency cycle this node is in; absent when none.
        CycleSize = 103,
        /// Hub score: 1 when the node is a hub, else absent.
        Hub = 104,
        /// 1 when nothing reaches the node, else absent.
        Unused = 105,
        /// Distinct test files with a dependency path to this file (SDD 9,
        /// Tests lens); the file itself is not counted. 0 means untested.
        TestsReaching = 106,
        /// Time of the newest commit that touched the file, Unix seconds.
        LastCommitTime = 120,
        CommitCount = 121,
        AuthorCount = 122,
        /// Lines blamed to the author with the most lines.
        TopAuthorLines = 123,
        /// Lines covered by blame.
        BlameLines = 124,
    }
}

impl MetricKey {
    /// The first value of the M2 lens metrics ([`MetricKey::Reach`]).
    pub const FIRST_LENS_VALUE: u16 = 100;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_pinned() {
        let pinned = [
            (MetricKey::Loc, 1),
            (MetricKey::Bytes, 2),
            (MetricKey::TotalLines, 3),
            (MetricKey::FirstCommitTime, 4),
            (MetricKey::SymbolCount, 5),
            (MetricKey::ParseErrorCount, 6),
            (MetricKey::FirstErrorLine, 7),
            (MetricKey::Complexity, 8),
            (MetricKey::FileComplexity, 9),
            (MetricKey::ExportedCount, 10),
            (MetricKey::MaxComplexity, 11),
            (MetricKey::Reach, 100),
            (MetricKey::FanIn, 101),
            (MetricKey::FanOut, 102),
            (MetricKey::CycleSize, 103),
            (MetricKey::Hub, 104),
            (MetricKey::Unused, 105),
            (MetricKey::TestsReaching, 106),
            (MetricKey::LastCommitTime, 120),
            (MetricKey::CommitCount, 121),
            (MetricKey::AuthorCount, 122),
            (MetricKey::TopAuthorLines, 123),
            (MetricKey::BlameLines, 124),
        ];
        assert_eq!(MetricKey::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(MetricKey::from_value(v), Some(k));
        }
        assert_eq!(MetricKey::from_value(0), None);
        assert_eq!(MetricKey::from_value(12), None);
        assert_eq!(MetricKey::from_value(107), None);
        assert_eq!(MetricKey::from_value(125), None);
        assert_eq!(
            MetricKey::from_value(MetricKey::FIRST_LENS_VALUE),
            Some(MetricKey::Reach)
        );
    }

    #[test]
    fn serde_round_trip() {
        for k in MetricKey::ALL {
            let j = serde_json::to_string(&k).unwrap();
            assert_eq!(serde_json::from_str::<MetricKey>(&j).unwrap(), k);
        }
    }
}
