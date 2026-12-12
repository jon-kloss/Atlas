//! Highlights one file and prints class counts and timing.
//! `cargo run --release -p atlas-parse --example highlight -- <file>`

use std::collections::BTreeMap;
use std::time::Instant;

use atlas_core::Lang;
use atlas_parse::highlight::{CLASS_NAMES, highlight};

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: highlight <file>");
        std::process::exit(2);
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(1);
        }
    };
    let Ok(text) = String::from_utf8(bytes) else {
        println!("skipped: not valid UTF-8");
        return;
    };
    let lang = Lang::from_path(std::path::Path::new(&path));
    let t = Instant::now();
    let r = highlight(lang, &text, None);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let mut counts = BTreeMap::new();
    for s in &r.spans {
        *counts.entry(CLASS_NAMES[s.class as usize]).or_insert(0u32) += 1;
    }
    println!(
        "{lang:?}: {} bytes, {} spans, {ms:.1} ms",
        text.len(),
        r.spans.len()
    );
    if let Some(why) = &r.skipped {
        println!("skipped: {why}");
    }
    for (name, n) in counts {
        println!("  {name}: {n}");
    }
}
