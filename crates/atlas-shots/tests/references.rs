//! Every scene drawn by the real renderer and compared with its committed
//! reference (#203). Writes the gallery to `$ATLAS_SHOTS_OUT`, or
//! `target/shots` in the workspace.
//!
//! Skips without an adapter unless `ATLAS_REQUIRE_ADAPTER=1`. References
//! come from Mesa lavapipe on Linux (CI); on another adapter only the checks
//! that need no reference decide.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use atlas_shots::{REGENERATE, SCENES, references_dir};

/// One process-wide lock for the tests that open a wgpu device (#268). libtest
/// runs the tests of this file on two threads, and two devices alive at once
/// on Mesa lavapipe drew wrong pixels in `blueprint-2d-whole` on CI. The app
/// only ever has one. Same fix as `atlas-render/tests/common` (#33) and
/// `atlas-bench` (#262). Needs plain `cargo test` (threads, one process).
static GPU: Mutex<()> = Mutex::new(());

/// Take this first thing in every test that draws, bound to a name
/// (`let _gpu = gpu_lock();`) so it is held to the end of the test.
#[must_use = "bind the guard to a name so the lock is held for the whole test"]
fn gpu_lock() -> MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn out_dir() -> PathBuf {
    std::env::var_os("ATLAS_SHOTS_OUT").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/shots"),
        PathBuf::from,
    )
}

#[test]
fn scenes_match_their_references() {
    let _gpu = gpu_lock();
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
    let _gpu = gpu_lock();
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

/// Guard: every test in this file that draws takes the lock before it opens
/// a device, so a new test cannot bring the concurrent devices back (#268).
#[test]
fn every_test_that_draws_takes_the_gpu_lock() {
    const OPENERS: [&str; 3] = ["atlas_shots::run(", "open_renderer(", "shoot("];
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/references.rs");
    let text = std::fs::read_to_string(path).unwrap();
    let guard_test = text.find("fn every_test_that_draws").unwrap();
    let mut checked = 0;
    for body in text[..guard_test].split("#[test]").skip(1) {
        let Some(at) = OPENERS.iter().filter_map(|o| body.find(o)).min() else {
            continue;
        };
        checked += 1;
        let name = body.split("fn ").nth(1).and_then(|r| r.split('(').next());
        assert!(
            body[..at].contains("let _gpu = gpu_lock();"),
            "{} opens a renderer without gpu_lock()",
            name.unwrap_or("?")
        );
    }
    assert!(checked >= 2, "expected the drawing tests; found {checked}");
}
