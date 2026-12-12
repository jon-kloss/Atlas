//! Print the units and containment counts of a folder.
use std::path::PathBuf;

use atlas_walk::units::disk_reader;
use atlas_walk::{WalkOptions, build_tree, discover_units, walk};

fn main() -> std::process::ExitCode {
    let Some(arg) = std::env::args_os().nth(1) else {
        eprintln!("usage: units <folder>");
        return std::process::ExitCode::from(2);
    };
    let root = PathBuf::from(arg);
    if !root.is_dir() {
        eprintln!("error: {}: not a folder", root.display());
        return std::process::ExitCode::FAILURE;
    }
    let res = walk(&WalkOptions::new(&root));
    let name = root
        .canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let units = discover_units(&res.files, &name, &disk_reader(&root));
    for u in &units {
        let r = u.root.display().to_string();
        println!(
            "{:?}\t{}\t{}",
            u.manifest,
            if r.is_empty() { "." } else { &r },
            u.name
        );
    }
    let t = build_tree(&res.files, &units);
    println!(
        "{} units, {} modules, {} files ({} outside any unit)",
        t.units.len(),
        t.modules.len(),
        res.files.len(),
        t.file_unit.iter().filter(|u| u.is_none()).count()
    );
    std::process::ExitCode::SUCCESS
}
