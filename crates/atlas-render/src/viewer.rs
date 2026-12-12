//! Pure parts of the viewer example (#5, #39): its command line and the
//! zoom limits that follow the city's size. Here rather than in the
//! example so its tests and the frame benchmark share them. No GPU.

use atlas_layout::SyntheticParams;
use glam::DVec2;

use crate::{FrameCap, MapCamera};

/// Nearest the viewer lets the eye get to its target, in cells: street level,
/// with buildings in view rather than the inside of a block or plate.
pub const MIN_VIEW_DISTANCE: f64 = 12.0;
/// Farthest the eye may get, as a multiple of the distance that fits the
/// whole city, so the city never shrinks to a speck.
pub const MAX_FIT_MULTIPLE: f64 = 2.0;

/// Zoom limits for one city: street level to a little beyond a full fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomLimits {
    pub min: f64,
    pub max: f64,
}

impl ZoomLimits {
    /// Limits for the ground rectangle `min..max`, seen through `camera`'s
    /// field of view and viewport.
    #[must_use]
    pub fn for_city(camera: &MapCamera, min: DVec2, max: DVec2) -> ZoomLimits {
        let mut fitted = *camera;
        fitted.fit(min, max);
        ZoomLimits {
            // A tiny city fits closer than street level: never force the eye
            // out beyond the fit.
            min: MIN_VIEW_DISTANCE.min(fitted.distance),
            max: fitted.distance * MAX_FIT_MULTIPLE,
        }
    }

    pub fn apply(&self, camera: &mut MapCamera) {
        camera.distance = camera.distance.clamp(self.min, self.max);
    }

    /// `MapCamera::zoom_about` with the scale limited first, so the point
    /// under the cursor stays fixed and the map never drifts at a limit.
    pub fn zoom_about(&self, camera: &mut MapCamera, screen: DVec2, scale: f64) {
        if !scale.is_finite() || camera.distance <= 0.0 {
            return;
        }
        let target = (camera.distance * scale).clamp(self.min, self.max);
        camera.zoom_about(screen, target / camera.distance);
    }
}

/// Command line of the viewer.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerArgs {
    pub buildings: u32,
    pub seed: u64,
    pub no_vsync: bool,
    /// Frame-rate cap (SDD 17.5), `--frame-cap 30|60|display`.
    pub frame_cap: FrameCap,
    /// Lens switches cut in one frame (SDD 17.4), `--reduced-motion`.
    pub reduced_motion: bool,
}

/// The most buildings any bench or viewer flag accepts. A larger city would
/// exhaust memory before the first frame (#46).
pub const MAX_BUILDINGS: u32 = 100_000_000;

pub const USAGE: &str = "usage: viewer [--buildings N] [--seed S] [--no-vsync] \
     [--frame-cap 30|60|display] [--reduced-motion]\n  \
     N: whole number, 1 to 100000000 (default 1000000)\n  \
     S: whole number, decimal or 0x hex (default: the generator's seed)\n  \
     --frame-cap: frames per second at most (default display: the display's rate)";

fn number(flag: &str, value: Option<&String>) -> Result<u64, String> {
    let v = value
        .ok_or_else(|| format!("{flag} needs a number"))?
        .replace('_', "");
    match v.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => v.parse(),
    }
    .map_err(|_| format!("{flag} needs a whole number, got {v:?}"))
}

/// Parses the arguments after the program name. Unknown or malformed
/// arguments are errors, never panics.
///
/// # Errors
/// A message naming the bad argument.
pub fn parse_args(args: &[String]) -> Result<ViewerArgs, String> {
    let mut out = ViewerArgs {
        buildings: 1_000_000,
        seed: SyntheticParams::default().seed,
        no_vsync: false,
        frame_cap: FrameCap::Display,
        reduced_motion: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--buildings" => {
                let n = number(a, it.next())?;
                out.buildings = u32::try_from(n)
                    .ok()
                    .filter(|&n| (1..=MAX_BUILDINGS).contains(&n))
                    .ok_or_else(|| format!("--buildings must be 1 to {MAX_BUILDINGS}, got {n}"))?;
            }
            "--seed" => out.seed = number(a, it.next())?,
            "--no-vsync" => out.no_vsync = true,
            "--frame-cap" => {
                let v = it.next().ok_or("--frame-cap needs 30, 60 or display")?;
                out.frame_cap = FrameCap::parse(v)
                    .ok_or_else(|| format!("--frame-cap must be 30, 60 or display, got {v:?}"))?;
            }
            "--reduced-motion" => out.reduced_motion = true,
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<ViewerArgs, String> {
        parse_args(&args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn building_count_has_a_documented_cap() {
        assert_eq!(parse(&["--buildings", "1"]).unwrap().buildings, 1);
        let top = MAX_BUILDINGS.to_string();
        assert_eq!(
            parse(&["--buildings", &top]).unwrap().buildings,
            MAX_BUILDINGS
        );
        for bad in ["0", "100000001", "4294967295", "4294967296"] {
            let e = parse(&["--buildings", bad]).unwrap_err();
            assert!(e.contains("1 to 100000000"), "{bad}: {e}");
        }
        assert!(USAGE.contains("100000000"));
    }
}
