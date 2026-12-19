//! Local syntax evidence for the error graph (SDD 8.1). No reachability
//! or dead-end judgement is made at parse time.

use crate::macros::numbered_enum;

numbered_enum! {
    /// The syntax that supplied a fact, before name or type resolution.
    pub enum ErrorKind: u8 {
        /// Source: an explicit throw.
        Throw = 1,
        /// Carrier: throw of the enclosing handler's parameter.
        Rethrow = 2,
        /// Carrier: Promise.reject(...).
        Reject = 3,
        /// Carrier: an await converts rejection to a local exception.
        Await = 4,
        /// Carrier: return of an error value or an explicit rejection.
        Return = 5,
        /// Sink: a try statement's catch clause.
        Catch = 6,
        /// Sink: a rejection callback on .catch or .then.
        Recovery = 7,
    }
}

/// One site in a file. Byte offsets are zero-based, ends exclusive. A sink
/// can itself contain a new source or carrier, including a rethrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ErrorFact<S> {
    /// Innermost enclosing symbol (parse index or stored NodeId).
    pub symbol: Option<S>,
    /// Start of the enclosing function, including anonymous callbacks
    /// without their own symbol. None at file scope.
    pub function: Option<u32>,
    pub kind: ErrorKind,
    /// Start byte of the keyword or call (method name for Recovery).
    pub site: u32,
    /// One-based line of the site.
    pub line: u32,
    /// Source bytes of the operand, or the protected try block / promise
    /// receiver for a sink. The latter must be interpreted in its function.
    pub evidence: (u32, u32),
    /// Site of the immediately applicable local sink, if observed.
    pub handler: Option<u32>,
}

impl<S> ErrorFact<S> {
    pub fn map_symbol<T>(self, f: impl FnOnce(S) -> T) -> ErrorFact<T> {
        ErrorFact {
            symbol: self.symbol.map(f),
            function: self.function,
            kind: self.kind,
            site: self.site,
            line: self.line,
            evidence: self.evidence,
            handler: self.handler,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ErrorKind::*;

    #[test]
    fn values_are_pinned() {
        let kinds = [Throw, Rethrow, Reject, Await, Return, Catch, Recovery];
        for (i, kind) in kinds.into_iter().enumerate() {
            assert_eq!(kind.value(), i as u8 + 1);
        }
    }
}
