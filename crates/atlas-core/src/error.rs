//! The one error type shared by Atlas crates.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// An Atlas error. `Clone` and serialisable so it can cross the interface
/// boundary as an event.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum AtlasError {
    /// A file system error. `path` is for people only (lossy).
    #[error("{}", match path { Some(p) => format!("{p}: {message}"), None => message.clone() })]
    Io {
        path: Option<String>,
        message: String,
    },
    #[error("store: {0}")]
    Store(String),
    #[error("schema version {}, expected {expected}", match found { Some(v) => v.to_string(), None => "missing".to_string() })]
    SchemaVersion { found: Option<u32>, expected: u32 },
    #[error("{file}: {message}")]
    Config { file: String, message: String },
    #[error("git: {0}")]
    Git(String),
    #[error("parse: {0}")]
    Parse(String),
    #[error("invalid: {0}")]
    Invalid(String),
}

impl AtlasError {
    /// An I/O error at `path`.
    pub fn io_at(path: &Path, err: &std::io::Error) -> AtlasError {
        AtlasError::Io {
            path: Some(path.to_string_lossy().into_owned()),
            message: err.to_string(),
        }
    }
}

impl From<std::io::Error> for AtlasError {
    fn from(err: std::io::Error) -> Self {
        AtlasError::Io {
            path: None,
            message: err.to_string(),
        }
    }
}

/// `Result` with [`AtlasError`].
pub type Result<T, E = AtlasError> = std::result::Result<T, E>;

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<AtlasError> {
        vec![
            AtlasError::Io {
                path: Some("a/b".into()),
                message: "denied".into(),
            },
            AtlasError::Io {
                path: None,
                message: "denied".into(),
            },
            AtlasError::Store("locked".into()),
            AtlasError::SchemaVersion {
                found: Some(1),
                expected: 2,
            },
            AtlasError::SchemaVersion {
                found: None,
                expected: 2,
            },
            AtlasError::Config {
                file: "atlas.toml".into(),
                message: "bad key".into(),
            },
            AtlasError::Git("no repo".into()),
            AtlasError::Parse("timeout".into()),
            AtlasError::Invalid("x".into()),
        ]
    }

    #[test]
    fn display() {
        let got: Vec<String> = all().iter().map(ToString::to_string).collect();
        assert_eq!(
            got,
            [
                "a/b: denied",
                "denied",
                "store: locked",
                "schema version 1, expected 2",
                "schema version missing, expected 2",
                "atlas.toml: bad key",
                "git: no repo",
                "parse: timeout",
                "invalid: x",
            ]
        );
    }

    #[test]
    fn serde_round_trip() {
        for e in all() {
            let j = serde_json::to_string(&e).unwrap();
            assert_eq!(serde_json::from_str::<AtlasError>(&j).unwrap(), e);
        }
        assert_eq!(
            serde_json::to_string(&AtlasError::Store("x".into())).unwrap(),
            r#"{"kind":"store","detail":"x"}"#
        );
    }

    #[test]
    fn from_io() {
        let e = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        assert_eq!(AtlasError::from(e).to_string(), "gone");
        let e = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        assert_eq!(
            AtlasError::io_at(Path::new("x/y"), &e).to_string(),
            "x/y: gone"
        );
    }
}
