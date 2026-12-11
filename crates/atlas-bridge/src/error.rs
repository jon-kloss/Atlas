/// Errors from loading rows, rendering templates and launching.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BridgeError {
    #[error("unknown editor `{0}`")]
    UnknownEditor(String),
    #[error("bad template in row `{row}`: {reason}")]
    BadTemplate { row: String, reason: String },
    #[error("launching in a terminal is not supported yet")]
    Unsupported,
    #[error("path is not absolute: {0}")]
    NotAbsolute(String),
    #[error("launch failed: {0}")]
    Launch(String),
}
