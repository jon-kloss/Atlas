//! Every scene drawn by the real renderer and compared with its committed
//! reference (#203). Writes the gallery to `$ATLAS_SHOTS_OUT`, or
//! `target/shots` in the workspace.
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`. References
//! come from Mesa lavapipe on Linux (CI); on another adapter only the checks
//! that need no reference decide.

use std::path::PathBuf;

use atlas_shots::{REGENERATE, SCENES, references_dir};

fn out_dir() -> PathBuf {
    std::env::var_os("ATLAS_SHOTS_OUT").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/shots"),
        PathBuf::from,
    )
}

#[test]
fn scenes_match_their_references() {
    let out = out_dir();
    let report = match atlas_shots::run(SCENES, &references_dir(), &out) {
        Ok(Some(r)) => r,
        Ok(None) => {
            println!("skipped: no adapter");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    print!("{}", report.summary());
    println!("gallery: {}", out.join("index.html").display());
    let failed: Vec<&str> = report
        .outcomes
        .iter()
        .filter(|o| !o.passed(report.compared))
        .map(|o| o.shot.scene.name)
        .collect();
    assert!(
        failed.is_empty(),
        "scenes failed: {}. Actual, expected and difference images are in {}. \
         If the change in look is intended, regenerate the references with \
         `{REGENERATE}` and say so in the pull request (crates/atlas-shots/README.md).",
        failed.join(", "),
        out.join("failures").display()
    );
}

/// The scenes drawn at a moment in time use an injected clock, never wall
/// time: drawn twice, each is byte-identical (#117).
#[test]
fn moment_scenes_draw_identically_twice() {
    use atlas_shots::scenes::{Moment, open_renderer, shoot};
    let moments: Vec<_> = SCENES
        .iter()
        .filter(|s| !matches!(s.moment, Moment::Settled))
        .copied()
        .collect();
    assert!(!moments.is_empty());
    let Some(renderer) = open_renderer().unwrap_or_else(|e| panic!("{e}")) else {
        println!("skipped: no adapter");
        return;
    };
    let (a, renderer) = shoot(renderer, &moments).unwrap_or_else(|e| panic!("{e}"));
    let (b, _) = shoot(renderer, &moments).unwrap_or_else(|e| panic!("{e}"));
    for (x, y) in a.iter().zip(&b) {
        assert!(
            x.image.rgb == y.image.rgb,
            "{} differs between runs",
            x.scene.name
        );
    }
}
