//! Saves the layout decision where `atlas doctor` can read it (SDD 18.7:
//! "`atlas doctor` reports which is active and why").
//!
//! One small JSON file, `layout.json`, in the cache root, rewritten at every
//! start. Failure to write is ignored: it only costs doctor its answer.

use std::path::Path;

use serde_json::json;

use crate::layout::LayoutChoice;

/// The file name; `atlas-cli` reads the same name.
pub const FILE: &str = "layout.json";

/// The file's text for a decision.
#[must_use]
pub fn render(choice: &LayoutChoice) -> String {
    json!({
        "layout": choice.mode.as_str(),
        "reason": choice.reason.kind(),
        "detail": choice.reason.detail(),
        "os": std::env::consts::OS,
        "atlas_version": atlas_core::VERSION,
    })
    .to_string()
}

/// Writes the decision into `dir`, through a temporary file so a reader never
/// sees half of it.
pub fn save_in(dir: &Path, choice: &LayoutChoice) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, render(choice))?;
    std::fs::rename(&tmp, dir.join(FILE))
}

/// Writes the decision into the cache root. Errors are ignored.
pub fn save(choice: &LayoutChoice) {
    if let Ok(root) = atlas_graph::location::cache_root_from_env() {
        let _ = save_in(&root, choice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{LayoutMode, LayoutReason};

    #[test]
    fn saved_file_names_layout_and_reason() {
        let dir = tempfile::tempdir().unwrap();
        let choice = LayoutChoice {
            mode: LayoutMode::Docked,
            reason: LayoutReason::SelfTestFailed("no web layer".into()),
        };
        save_in(dir.path(), &choice).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.path().join(FILE)).unwrap()).unwrap();
        assert_eq!(v["layout"], "docked");
        assert_eq!(v["reason"], "self-test-failed");
        assert_eq!(v["detail"], "no web layer");
        assert!(!dir.path().join("layout.json.tmp").exists());
    }
}
