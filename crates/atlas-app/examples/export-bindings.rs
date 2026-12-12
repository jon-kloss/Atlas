//! Writes the TypeScript bindings for `atlas-api` to
//! `ui/src/api/bindings.ts` (#121). Run after changing any API type or
//! command: `cargo run -p atlas-app --example export-bindings`.

use std::path::PathBuf;

fn main() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/api/bindings.ts");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("create ui/src/api");
    }
    if let Err(e) = atlas_app::api::export_bindings(&path) {
        eprintln!("export-bindings: {e}");
        std::process::exit(1);
    }
    println!("wrote {}", path.display());
}
