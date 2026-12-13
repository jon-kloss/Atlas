//! The map screenshot suite (#203, decision 0033).
//!
//! Fixed scenes ([`scenes::SCENES`]) drawn offscreen through `MapRenderer` at
//! a fixed size, compared with committed reference PNGs within a
//! [`TOLERANCE`], checked for sanity without references (not one colour, the
//! city covers part of the frame, the caps of decision 0004 hold) and written
//! out as a gallery (`index.html` beside the PNGs). See the README.

pub mod gallery;
pub mod image;
pub mod scenes;

use std::path::{Path, PathBuf};

use atlas_scene::Caps;

pub use image::{Difference, Image, Tolerance, difference, difference_image};
pub use scenes::{SCENES, SIZE, Scene, Shot};

/// When a scene matches its reference. Chosen from differences measured
/// between Mesa lavapipe versions (the README has the numbers).
pub const TOLERANCE: Tolerance = Tolerance {
    pixel_threshold: 24,
    max_share: 0.002,
};

/// The one command that regenerates every reference, on Linux with Mesa
/// lavapipe and no GPU (see the README).
pub const REGENERATE: &str = "ATLAS_REQUIRE_ADAPTER=1 cargo run --release -p atlas-shots -- update";

/// The committed references, one `<name>.png` per scene.
#[must_use]
pub fn references_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("references")
}

/// Whether `info` is the adapter the references come from: Mesa lavapipe,
/// the Vulkan llvmpipe (Mesa's OpenGL llvmpipe draws differently).
#[must_use]
pub fn is_reference_adapter(info: &atlas_render::AdapterInfo) -> bool {
    use atlas_render::Backends;
    info.name.contains("llvmpipe") && Backends::from(info.backend) == Backends::VULKAN
}

/// An error when the renderer drew below [`scenes::QUALITY`] on the
/// reference adapter: the references would not apply, and a silent fall
/// back would hide it.
fn check_quality(renderer: &atlas_render::Renderer, compared: bool) -> Result<(), String> {
    let got = renderer.quality();
    if compared && got != scenes::QUALITY {
        return Err(format!(
            "the scenes are drawn at {:?} but this device gives only {got:?}; \
             the references need it",
            scenes::QUALITY
        ));
    }
    Ok(())
}

/// What became of one scene's comparison with its reference.
#[derive(Clone, Debug, PartialEq)]
pub enum Comparison {
    /// Within the tolerance.
    Matches(Difference),
    /// Over the tolerance.
    Differs(Difference),
    /// Not the same width and height as the reference.
    WrongSize { reference: (u32, u32) },
    /// No reference file, or it does not read.
    Missing(String),
}

impl Comparison {
    #[must_use]
    pub fn passed(&self) -> bool {
        matches!(self, Comparison::Matches(_))
    }

    /// One line for logs and the gallery.
    #[must_use]
    pub fn describe(&self) -> String {
        let d = |d: &Difference| {
            format!(
                "{} of {} pixels over the threshold ({:.3}%), {} differ at all, largest channel difference {}",
                d.differing,
                d.pixels,
                d.share() * 100.0,
                d.any,
                d.max_delta
            )
        };
        match self {
            Comparison::Matches(x) => format!("matches: {}", d(x)),
            Comparison::Differs(x) => format!("DIFFERS: {}", d(x)),
            Comparison::WrongSize { reference } => format!(
                "WRONG SIZE: reference is {}x{}, scene is {}x{}",
                reference.0, reference.1, SIZE.0, SIZE.1
            ),
            Comparison::Missing(why) => format!(
                "MISSING REFERENCE: {why}. Regenerate with `{REGENERATE}` \
                 (see crates/atlas-shots/README.md)"
            ),
        }
    }
}

/// Compares `actual` with the reference `<name>.png` in `references`.
#[must_use]
pub fn compare(actual: &Image, name: &str, references: &Path, tol: Tolerance) -> Comparison {
    let path = references.join(format!("{name}.png"));
    if !path.exists() {
        return Comparison::Missing(format!("no file {}", path.display()));
    }
    let expected = match Image::read_png(&path) {
        Ok(e) => e,
        Err(e) => return Comparison::Missing(e),
    };
    match difference(actual, &expected, tol.pixel_threshold) {
        None => Comparison::WrongSize {
            reference: (expected.width, expected.height),
        },
        Some(d) if d.within(tol) => Comparison::Matches(d),
        Some(d) => Comparison::Differs(d),
    }
}

/// Checks that need no reference: what is wrong, empty when nothing is.
#[must_use]
pub fn sanity(shot: &Shot) -> Vec<String> {
    let mut problems = Vec::new();
    let img = &shot.image;
    let mut colours: Vec<[u8; 3]> = img
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| [p[0], p[1], p[2]])
        .collect();
    colours.sort_unstable();
    colours.dedup();
    if colours.len() < 16 {
        problems.push(format!(
            "only {} distinct colours: the map is (nearly) one colour",
            colours.len()
        ));
    }
    let ground = shot.scene.theme.theme().ground;
    let covered = img
        .rgb
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|p| (0..3).any(|i| p[i].abs_diff(ground[i]) > 24))
        .count();
    let cover = covered as f64 / img.pixels() as f64;
    if cover < shot.scene.min_cover {
        problems.push(format!(
            "the city covers {:.1}% of the frame, below the scene's {:.1}%",
            cover * 100.0,
            shot.scene.min_cover * 100.0
        ));
    }
    let caps = Caps::default();
    let r = &shot.stats.render;
    if r.instances == 0 {
        problems.push("no building instances drawn".into());
    }
    if r.instances > caps.instances {
        problems.push(format!(
            "{} instances drawn, over the cap of {} (decision 0004)",
            r.instances, caps.instances
        ));
    }
    if r.draw_calls > caps.draw_calls {
        problems.push(format!(
            "{} draw calls, over the cap of {} (decision 0004)",
            r.draw_calls, caps.draw_calls
        ));
    }
    if shot.stats.mismatched != 0 {
        problems.push(format!(
            "{} planned batches had no matching buffer",
            shot.stats.mismatched
        ));
    }
    if shot.scene.labels && r.glyphs == 0 {
        problems.push("labels on but no glyph drawn".into());
    }
    // Placement cut off by a budget would leave labels out by machine
    // speed, not by the scene (#286).
    if shot.labels.cut_off {
        problems.push(format!(
            "label placement cut off after {} of {} candidates",
            shot.labels.tried, shot.labels.candidates
        ));
    }
    problems
}

/// One scene's result.
pub struct Outcome {
    pub shot: Shot,
    pub comparison: Comparison,
    pub problems: Vec<String>,
}

impl Outcome {
    /// Sanity checks hold and, when `compared`, the reference matches.
    #[must_use]
    pub fn passed(&self, compared: bool) -> bool {
        (!compared || self.comparison.passed()) && self.problems.is_empty()
    }
}

/// The suite's result.
pub struct Report {
    pub adapter: String,
    /// Whether the references apply on this adapter: they come from Mesa
    /// lavapipe (llvmpipe) on Linux, as in CI. Elsewhere only the sanity
    /// checks decide; the comparison is shown for information.
    pub compared: bool,
    /// The quality drawn; below [`scenes::QUALITY`] only off the reference
    /// adapter.
    pub quality: atlas_render::RenderQuality,
    pub outcomes: Vec<Outcome>,
    /// Scenes not drawn on this adapter (see [`run`]).
    pub skipped: Vec<&'static str>,
}

impl Report {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.outcomes.iter().all(|o| o.passed(self.compared))
    }

    /// One block of text: a line per scene.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut s = format!(
            "adapter: {}{}\nquality: {:?}\nsize: {}x{}, tolerance: channel difference over {}, at most {:.2}% of pixels\n",
            self.adapter,
            if self.compared {
                ""
            } else {
                " (not the reference adapter: sanity checks only)"
            },
            self.quality,
            SIZE.0,
            SIZE.1,
            TOLERANCE.pixel_threshold,
            TOLERANCE.max_share * 100.0
        );
        for o in &self.outcomes {
            s += &format!(
                "{:<26} {}\n{:<26} {}\n",
                o.shot.scene.name,
                o.comparison.describe(),
                "",
                o.shot.drawn()
            );
            for p in &o.problems {
                s += &format!("{:<26} SANITY: {p}\n", "");
            }
        }
        for name in &self.skipped {
            s += &format!("{name:<26} not drawn on this adapter (1,000,000 buildings)\n");
        }
        if self.passed() {
            s += "PASSED\n";
        } else {
            s += &format!(
                "FAILED. If the change in look is intended, regenerate the references with \
                 `{REGENERATE}` and say so in the pull request (crates/atlas-shots/README.md).\n"
            );
        }
        s
    }
}

/// Draws every scene, compares it with `references` and writes the gallery
/// into `out`: `<name>.png` for every scene, and for a scene that does not
/// match, `failures/<name>.actual.png`, `.expected.png` and `.diff.png`.
/// Off the reference adapter the 1,000,000-building scenes are left out
/// (`Report::skipped`): the Windows runner's software adapter runs out of
/// memory on them. `Ok(None)` when there is no adapter and one is not
/// required.
///
/// # Errors
/// The renderer failed, or a file could not be written.
pub fn run(scenes: &[Scene], references: &Path, out: &Path) -> Result<Option<Report>, String> {
    let Some(renderer) = scenes::open_renderer()? else {
        return Ok(None);
    };
    let info = renderer.adapter_info();
    let adapter = format!("{} ({:?}, {})", info.name, info.backend, info.driver_info);
    let compared = is_reference_adapter(info);
    check_quality(&renderer, compared)?;
    let quality = renderer.quality();
    // The 1,000,000-building city runs the Windows CI runner's software
    // adapter out of memory; off the reference adapter it is left out.
    let (scenes, skipped): (Vec<Scene>, Vec<Scene>) = scenes
        .iter()
        .partition(|s| compared || s.city != scenes::City::Million);
    let skipped = skipped.iter().map(|s| s.name).collect();
    let (shots, _renderer) = scenes::shoot(renderer, &scenes)?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    // Failure images of an earlier run would sit beside a passing gallery.
    let failures = out.join("failures");
    if failures.exists() {
        std::fs::remove_dir_all(&failures).map_err(|e| format!("{}: {e}", failures.display()))?;
    }
    let mut outcomes = Vec::with_capacity(shots.len());
    for shot in shots {
        let name = shot.scene.name;
        shot.image.write_png(&out.join(format!("{name}.png")))?;
        let comparison = compare(&shot.image, name, references, TOLERANCE);
        if !comparison.passed() {
            let failures = out.join("failures");
            std::fs::create_dir_all(&failures)
                .map_err(|e| format!("{}: {e}", failures.display()))?;
            shot.image
                .write_png(&failures.join(format!("{name}.actual.png")))?;
            if let Ok(expected) = Image::read_png(&references.join(format!("{name}.png"))) {
                expected.write_png(&failures.join(format!("{name}.expected.png")))?;
                if let Some(d) = difference_image(&shot.image, &expected, TOLERANCE.pixel_threshold)
                {
                    d.write_png(&failures.join(format!("{name}.diff.png")))?;
                }
            }
        }
        let problems = sanity(&shot);
        outcomes.push(Outcome {
            shot,
            comparison,
            problems,
        });
    }
    let report = Report {
        adapter,
        compared,
        quality,
        outcomes,
        skipped,
    };
    gallery::write(&report, out)?;
    std::fs::write(out.join("summary.txt"), report.summary())
        .map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Some(report))
}

/// Draws every scene and writes it as the new reference in `references`,
/// except a scene that fails the sanity checks. Each outcome compares the
/// scene with the reference it replaces. `Ok(None)` without an adapter.
///
/// # Errors
/// The adapter is not Mesa lavapipe, the renderer failed, or a file could
/// not be written.
pub fn update(scenes: &[Scene], references: &Path) -> Result<Option<Report>, String> {
    let Some(renderer) = scenes::open_renderer()? else {
        return Ok(None);
    };
    let info = renderer.adapter_info();
    let adapter = format!("{} ({:?}, {})", info.name, info.backend, info.driver_info);
    let compared = is_reference_adapter(info);
    if !compared {
        return Err(format!(
            "references come from Mesa lavapipe (llvmpipe) only; this adapter is {adapter}. \
             Regenerate on Linux with mesa-vulkan-drivers and no GPU, as CI runs \
             (crates/atlas-shots/README.md)"
        ));
    }
    check_quality(&renderer, compared)?;
    let quality = renderer.quality();
    let (shots, _renderer) = scenes::shoot(renderer, scenes)?;
    std::fs::create_dir_all(references).map_err(|e| format!("{}: {e}", references.display()))?;
    let mut outcomes = Vec::new();
    for shot in shots {
        // Compared before it is overwritten: the summary shows what changed.
        let comparison = compare(&shot.image, shot.scene.name, references, TOLERANCE);
        let problems = sanity(&shot);
        // A scene that fails the sanity checks is never written.
        if problems.is_empty() {
            shot.image
                .write_png(&references.join(format!("{}.png", shot.scene.name)))?;
        }
        outcomes.push(Outcome {
            shot,
            comparison,
            problems,
        });
    }
    Ok(Some(Report {
        adapter,
        compared,
        quality,
        outcomes,
        skipped: Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_reference_fails_with_a_clear_message() {
        let dir = std::env::temp_dir().join(format!("atlas-shots-missing-{}", std::process::id()));
        let img = Image::filled(SIZE.0, SIZE.1, [0, 0, 0]);
        let c = compare(&img, "no-such-scene", &dir, TOLERANCE);
        assert!(!c.passed());
        let msg = c.describe();
        assert!(msg.starts_with("MISSING REFERENCE"), "{msg}");
        assert!(msg.contains("no-such-scene.png"), "{msg}");
        assert!(msg.contains("atlas-shots -- update"), "{msg}");
    }

    #[test]
    fn a_reference_of_another_size_fails() {
        let dir = std::env::temp_dir().join(format!("atlas-shots-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Image::filled(4, 4, [0, 0, 0])
            .write_png(&dir.join("small.png"))
            .unwrap();
        let img = Image::filled(SIZE.0, SIZE.1, [0, 0, 0]);
        let c = compare(&img, "small", &dir, TOLERANCE);
        assert_eq!(c, Comparison::WrongSize { reference: (4, 4) });
        assert!(c.describe().starts_with("WRONG SIZE"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comparison_follows_the_tolerance() {
        let dir = std::env::temp_dir().join(format!("atlas-shots-tol-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reference = Image::filled(100, 100, [40, 40, 40]);
        reference.write_png(&dir.join("r.png")).unwrap();
        let mut img = reference.clone();
        // 0.2% of 10,000 pixels: 20 may differ.
        for i in 0..20 {
            img.set(i, 0, [200, 40, 40]);
        }
        assert!(compare(&img, "r", &dir, TOLERANCE).passed());
        img.set(0, 1, [200, 40, 40]);
        assert!(matches!(
            compare(&img, "r", &dir, TOLERANCE),
            Comparison::Differs(_)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
