//! Print the units and containment counts of a folder.
use std::path::PathBuf;

use atlas_walk::archetypes::classify_units;
use atlas_walk::units::disk_reader;
use atlas_walk::{WalkOptions, build_tree, discover_units_with, walk};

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
    let read = disk_reader(&root);
    let units = discover_units_with(&res.files, &res.submodule_roots, &name, &read);
    let t = build_tree(&res.files, &units);
    for problem in &res.config_problems {
        eprintln!("atlas.toml: {}", problem.message);
    }
    // Before the parse stage only paths and manifest data are available.
    let districts = classify_units(&t, &res.files, &res.unit_overrides, &read, |_| &[]);
    for (u, district) in t.units.iter().zip(districts) {
        let r = u.root.display().to_string();
        println!(
            "{:?}\t{}\t{}\t{:?} {:?}",
            u.manifest,
            if r.is_empty() { "." } else { &r },
            u.name,
            district.archetype,
            district.flags
        );
        println!(
            "  detected {:?} from {} ({})",
            district.detected,
            district.evidence.path.display(),
            district.evidence.reason
        );
        if let Some(e) = district.runnable {
            println!("  runnable target in {} ({})", e.path.display(), e.reason);
        }
        if district.applied != Default::default() {
            println!("  .atlas/atlas.toml {:?}", district.applied);
        }
    }
    println!(
        "{} units, {} modules, {} files ({} outside any unit)",
        t.units.len(),
        t.modules.len(),
        res.files.len(),
        t.file_unit.iter().filter(|u| u.is_none()).count()
    );
    std::process::ExitCode::SUCCESS
}
