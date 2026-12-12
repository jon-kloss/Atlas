//! `cargo run --release -p atlas-walk --example detect_report -- <folder> [--list N]`
//! Counts of generated, minified and vendored files, and sample paths.
use atlas_walk::{FileKind, NodeFlags, WalkOptions, walk};

fn main() {
    let mut args = std::env::args_os().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: detect_report <folder> [--list N]");
        std::process::exit(2);
    };
    let n: usize = match (args.next(), args.next()) {
        (Some(_), Some(v)) => v.to_string_lossy().parse().unwrap_or(20),
        _ => 0,
    };
    if !std::path::Path::new(&path).is_dir() {
        eprintln!("error: {}: not a folder", path.to_string_lossy());
        std::process::exit(1);
    }
    let r = walk(&WalkOptions::new(path));
    let gen_: Vec<_> = r
        .files
        .iter()
        .filter(|f| f.kind == FileKind::Generated)
        .collect();
    let min = gen_
        .iter()
        .filter(|f| f.flags.contains(NodeFlags::MINIFIED))
        .count();
    let ven = r
        .files
        .iter()
        .filter(|f| f.kind == FileKind::Vendored)
        .count();
    println!(
        "files {}  generated {}  (minified {})  vendored files {}  vendored_dirs {}",
        r.files.len(),
        gen_.len(),
        min,
        ven,
        r.vendored_dirs.len()
    );
    for d in &r.vendored_dirs {
        println!("dir {}", d.display());
    }
    if n > 0 {
        let step = gen_.len().checked_div(n).unwrap_or(1).max(1);
        for f in gen_.iter().step_by(step).take(n) {
            println!(
                "gen {} ({} bytes, {} lines, longest {}){}",
                f.rel_path.display(),
                f.size,
                f.scan.as_ref().map_or(0, |s| s.total_lines),
                f.scan.as_ref().map_or(0, |s| s.max_line_bytes),
                if f.flags.contains(NodeFlags::MINIFIED) {
                    " minified"
                } else {
                    ""
                }
            );
        }
    }
}
