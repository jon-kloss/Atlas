//! `ui/src/api/bindings.ts` must be what `atlas-api` generates today (#121).

use std::path::PathBuf;

#[test]
fn committed_bindings_are_fresh() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let committed = root.join("ui/src/api/bindings.ts");
    let dir = std::env::temp_dir().join(format!("atlas-bindings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fresh = dir.join("bindings.ts");
    atlas_app::api::export_bindings(&fresh).unwrap();
    let fresh_bytes = std::fs::read(&fresh).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let committed_bytes = std::fs::read(&committed).unwrap_or_default();
    assert!(
        fresh_bytes == committed_bytes,
        "ui/src/api/bindings.ts is stale or missing. Regenerate it with\n\n    \
         cargo run -p atlas-app --example export-bindings\n\nand commit the result."
    );
}

#[test]
fn bindings_have_no_bigint() {
    let text = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/api/bindings.ts"),
    )
    .unwrap_or_default();
    assert!(!text.is_empty(), "ui/src/api/bindings.ts is missing");
    assert!(
        !text.contains("bigint"),
        "an API type exports a 64-bit integer"
    );
}
