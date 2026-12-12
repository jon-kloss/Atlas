//! `cargo run --release -p atlas-walk --example walk -- <path>`
use atlas_walk::{Lang, WalkOptions, walk};

fn main() -> std::process::ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: walk <path>");
        return std::process::ExitCode::from(2);
    };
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
