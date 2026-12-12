//! Why a file did not parse cleanly (SDD 17.3, 21).

use crate::macros::numbered_enum;

numbered_enum! {
    /// The kinds of parse problem. The store keeps a problem as flag bits
    /// plus the `ParseErrorCount` metric (see [`ProblemKind::metric_code`]),
    /// so these numbers are for the interface and tests, not for SQLite.
    #[serde(rename_all = "snake_case")]
    pub enum ProblemKind: u8 {
        /// The tree has error or missing nodes; the symbols that parsed are kept.
        SyntaxErrors = 1,
        /// The per-file time limit ended the parse.
        TimedOut = 2,
        /// Bracket nesting past the cap: not parsed.
        TooDeep = 3,
        /// The file could not be read.
        Unreadable = 4,
        /// Over the parse size limit: mapped at file level only (SDD 18.2).
        TooLarge = 5,
        /// A known language with no grammar: structure only.
        NoGrammar = 6,
    }
}

impl ProblemKind {
    /// The `ParseErrorCount` value that marks a file that was not parsed for
    /// this reason: -1 timed out, -2 too deep, -3 unreadable, -4 too large.
    /// `None` for syntax errors (a positive count) and for no grammar (the
    /// `STRUCTURE_ONLY` flag alone).
    pub const fn metric_code(self) -> Option<f64> {
        match self {
            ProblemKind::TimedOut => Some(-1.0),
            ProblemKind::TooDeep => Some(-2.0),
            ProblemKind::Unreadable => Some(-3.0),
            ProblemKind::TooLarge => Some(-4.0),
            ProblemKind::SyntaxErrors | ProblemKind::NoGrammar => None,
        }
    }

    /// The kind a negative `ParseErrorCount` value stands for.
    pub fn from_metric_code(v: f64) -> Option<ProblemKind> {
        match v as i64 {
            -1 => Some(ProblemKind::TimedOut),
            -2 => Some(ProblemKind::TooDeep),
            -3 => Some(ProblemKind::Unreadable),
            -4 => Some(ProblemKind::TooLarge),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_pinned() {
        let pinned = [
            (ProblemKind::SyntaxErrors, 1),
            (ProblemKind::TimedOut, 2),
            (ProblemKind::TooDeep, 3),
            (ProblemKind::Unreadable, 4),
            (ProblemKind::TooLarge, 5),
            (ProblemKind::NoGrammar, 6),
        ];
        assert_eq!(ProblemKind::ALL, pinned.map(|(k, _)| k));
        for (k, v) in pinned {
            assert_eq!(k.value(), v);
            assert_eq!(ProblemKind::from_value(v), Some(k));
        }
        assert_eq!(ProblemKind::from_value(0), None);
        assert_eq!(ProblemKind::from_value(7), None);
    }

    #[test]
    fn metric_codes_round_trip() {
        for k in ProblemKind::ALL {
            if let Some(c) = k.metric_code() {
                assert!(c < 0.0);
                assert_eq!(ProblemKind::from_metric_code(c), Some(k));
            }
        }
        assert_eq!(ProblemKind::from_metric_code(3.0), None);
        assert_eq!(ProblemKind::from_metric_code(0.0), None);
        assert_eq!(ProblemKind::from_metric_code(-5.0), None);
    }
}
