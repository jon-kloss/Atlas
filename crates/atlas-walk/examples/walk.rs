//! `cargo run --release -p atlas-walk --example walk -- <path>`
use atlas_walk::{FileKind, Lang, WalkOptions, walk};

fn main() -> std::process::ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: walk <path>");
        return std::process::ExitCode::from(2);
    };
    if !std::path::Path::new(&path).is_dir() {
        eprintln!("error: {}: not a folder", path.to_string_lossy());
        return std::process::ExitCode::FAILURE;
    }
    let r = walk(&WalkOptions::new(path));
    let s = &r.stats;
    println!(
        "files {}  bytes {}  dirs {}  pruned {}  large {}  symlinks {}  errors {}",
        s.files, s.bytes, s.dirs, s.skipped_ignored, s.skipped_large, s.symlinks, s.errors
    );
    println!(
        "walk_ms {:.1}  hash_ms(thread-sum) {:.1}",
        s.walk_ms, s.hash_ms
    );
    for lang in Lang::ALL {
        let n = r
            .files
            .iter()
            .filter(|f| f.lang == lang && !f.is_symlink)
            .count();
        println!("{lang:?}: {n}");
    }
    for kind in [
        FileKind::Source,
        FileKind::Test,
        FileKind::Data,
        FileKind::Config,
        FileKind::Asset,
        FileKind::Doc,
        FileKind::Generated,
        FileKind::Vendored,
    ] {
        let n = r.files.iter().filter(|f| f.kind == kind).count();
        println!("kind {kind:?}: {n}");
    }
    let n_min = r
        .files
        .iter()
        .filter(|f| f.flags.contains(atlas_walk::NodeFlags::MINIFIED))
        .count();
    println!("minified {n_min}  vendored_dirs {}", r.vendored_dirs.len());
    let lines: u64 = r
        .files
        .iter()
        .filter_map(|f| f.scan.as_ref())
        .map(|s| u64::from(s.total_lines))
        .sum();
    println!("lines {lines}");
    for e in r.errors.iter().take(10) {
        eprintln!("error: {:?}: {}", e.path, e.message);
    }
    for p in &r.config_problems {
        let at = p.line.map(|l| format!("line {l}: ")).unwrap_or_default();
        eprintln!("atlas.toml {:?}: {at}{}", p.severity, p.message);
    }
    if s.errors > 0 && s.files == 0 {
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
