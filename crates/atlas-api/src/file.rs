//! Files of the open repository in the code panel (#142, SDD 13.1, 20).
//!
//! The page names a file by its [`NodeId`], never by a path. Reading
//! answers with a `file` frame ([`crate::frame::FileMeta`] and the editor
//! text); saving sends the editor text back as a raw body with the node and
//! the hash the editor last saw, and answers a [`SaveOutcome`].
//!
//! # Editor text
//!
//! The editor holds the file's text with the byte-order mark removed and,
//! for a file whose line endings are all `\r\n` or all `\r`, every ending
//! turned into `\n`. A file with mixed endings keeps every `\r` in the
//! text. Saving does the exact inverse, so an unedited text saves back to
//! the same bytes.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::NodeId;

/// How the bytes on disk are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Encoding {
    /// UTF-8 without a byte-order mark (also plain ASCII and empty files).
    Utf8,
    /// UTF-8 starting with the byte-order mark `EF BB BF`.
    Utf8Bom,
    /// Anything else: UTF-16 with a byte-order mark, or bytes that are not
    /// valid UTF-8. Shown read-only.
    Other,
}

/// The line endings of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
    /// More than one kind; the editor text keeps them as they are.
    Mixed,
    /// No line ending at all.
    None,
}

/// Why a file opens read-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ReadOnlyReason {
    /// Over 5 MB (SDD 13.1). Over 64 MB the text is not sent at all.
    TooLarge,
    /// Over 100,000 lines (SDD 13.1).
    TooManyLines,
    /// Not UTF-8: shown decoded, with replacement characters where needed,
    /// and never saved, since saving could not give the same bytes back.
    NotUtf8,
    /// A binary file: metadata only, no text.
    Binary,
    /// The file system does not let Atlas write it.
    NotWritable,
}

/// What a save did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SaveOutcome {
    /// The text was written; `disk_hash` is the hash of the bytes now on
    /// disk, the `expected_hash` of the next save.
    Saved { disk_hash: String },
    /// The file on disk is not the one the editor last saw: nothing was
    /// written. `disk_hash` is the hash on disk now, `None` when the file
    /// is gone.
    Conflict { disk_hash: Option<String> },
    /// The file may not be saved; nothing was written.
    Refused { reason: ReadOnlyReason },
}

/// A file open in the code panel changed on disk, by something other than
/// Atlas's own save (#142). `generation` counts these changes since the app
/// started, so the same file changing twice is two values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DiskChange {
    pub generation: u32,
    /// The file; `None` before any change.
    pub node: Option<NodeId>,
    /// Hash of the bytes on disk now; `None` when the file is gone.
    pub disk_hash: Option<String>,
    /// The file was deleted (or moved where Atlas does not follow).
    pub deleted: bool,
}

/// The header of `save_file` naming the file.
pub const NODE_HEADER: &str = "x-atlas-node";
/// The header of `save_file` holding the hash the editor last saw; empty
/// when the editor expects no file on disk (it was deleted and is being
/// saved again).
pub const EXPECTED_HASH_HEADER: &str = "x-atlas-expected-hash";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_shapes() {
        assert_eq!(
            serde_json::to_value(SaveOutcome::Saved {
                disk_hash: "ab".into()
            })
            .unwrap(),
            json!({"type": "saved", "diskHash": "ab"})
        );
        assert_eq!(
            serde_json::to_value(SaveOutcome::Conflict { disk_hash: None }).unwrap(),
            json!({"type": "conflict", "diskHash": null})
        );
        assert_eq!(
            serde_json::to_value(SaveOutcome::Refused {
                reason: ReadOnlyReason::TooManyLines
            })
            .unwrap(),
            json!({"type": "refused", "reason": "tooManyLines"})
        );
        assert_eq!(
            serde_json::to_value(Encoding::Utf8Bom).unwrap(),
            json!("utf8Bom")
        );
        assert_eq!(
            serde_json::to_value(LineEnding::CrLf).unwrap(),
            json!("crLf")
        );
    }
}
