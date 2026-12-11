//! Metric keys (SDD 18.4 `metric.key`).

use crate::macros::numbered_enum;

numbered_enum! {
    /// What a `metric` row measures. Zero is unused. Values from 100 up are
    /// reserved for the lens metrics of M2 (reach and so on).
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
    }
}

impl MetricKey {
    /// The first value reserved for M2 lens metrics.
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
        ];
        assert_eq!(MetricKey::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(MetricKey::from_value(v), Some(k));
        }
        assert_eq!(MetricKey::from_value(0), None);
        assert_eq!(MetricKey::from_value(8), None);
        assert!(
            MetricKey::ALL
                .iter()
                .all(|k| k.value() < MetricKey::FIRST_LENS_VALUE)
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
