//! `atlas-fontbake [--fonts <dir>] [--out <dir>]`: bakes the text atlases.
//!
//! Defaults are the repository paths, so from the repository root
//! `cargo run --release -p atlas-fontbake` rewrites
//! `crates/atlas-render/assets/text/` from `assets/fonts/`.

use std::path::PathBuf;
use std::process::ExitCode;

use atlas_fontbake::{FONTS, bake};

fn main() -> ExitCode {
    let mut fonts = PathBuf::from("assets/fonts");
    let mut out = PathBuf::from("crates/atlas-render/assets/text");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let target = match arg.as_str() {
            "--fonts" => &mut fonts,
            "--out" => &mut out,
            _ => {
                eprintln!("usage: atlas-fontbake [--fonts <dir>] [--out <dir>]");
                return ExitCode::FAILURE;
            }
        };
        let Some(value) = args.next() else {
            eprintln!("{arg} needs a value");
            return ExitCode::FAILURE;
        };
        *target = PathBuf::from(value);
    }
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("cannot create {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    for (file, name) in FONTS {
        let path = fonts.join(file);
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("cannot read {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        let baked = match bake(&bytes) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("{}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        };
        for (ext, data) in [("png", &baked.png), ("atlasfont", &baked.table)] {
            let dest = out.join(format!("{name}.{ext}"));
            if let Err(e) = std::fs::write(&dest, data) {
                eprintln!("cannot write {}: {e}", dest.display());
                return ExitCode::FAILURE;
            }
        }
        println!(
            "{name}: {} glyphs ({} packed, page {:.0}% full), {} kerning pairs, png {} bytes, table {} bytes",
            baked.glyphs,
            baked.packed,
            baked.fill * 100.0,
            baked.kern_pairs,
            baked.png.len(),
            baked.table.len()
        );
    }
    ExitCode::SUCCESS
}
