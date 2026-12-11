//! The scripted camera path for frame-time capture (SDD 19 "Frame capture",
//! decision 0002), shared by the bare-renderer benchmark (#8) and the shell
//! benchmark (#14).
//!
//! The path is data: a list of [`Keyframe`]s over a unit city, so the same
//! script flies over a city of any size. A pose is a pure function of the
//! frame index and the frame count, never of time, so every machine renders
//! exactly the same frames:
//!
//! 1. the whole city, seen from high and slightly tilted;
//! 2. descent to one district;
//! 3. down to module level;
//! 4. down to street level;
//! 5. a low pass across several districts;
//! 6. a climb to mid height and a full turn there;
//! 7. a climb back out to the whole city.
//!
//! Only `+ - * /` and `sqrt` are used, which IEEE 754 rounds exactly, so the
//! pose list is bit-identical on every platform (a test asserts its hash).
//!
//! World convention as in the rest of the scene: x east, y north, a city of
//! extent `(w, h)` covers `x in [0, w]` and `y in [-h, 0]`. A keyframe's `u`
//! runs west to east and `v` north to south, both from 0 to 1.

/// Frames in the gate run (decision 0002: one minute at 60 frames per second).
pub const DEFAULT_FRAMES: u32 = 3_600;

/// One camera pose, in the terms of the renderer's map camera: the ground
/// point looked at (world cells), eye distance (cells), heading (radians
/// clockwise from north) and tilt (radians from straight down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    pub target: [f64; 2],
    pub distance: f64,
    pub heading: f64,
    pub tilt: f64,
}

/// A point on the path.
///
/// `distance` is a fraction of the city's larger side, never below
/// `min_distance` cells, so street level stays at street level in a small
/// city. Headings are not wrapped: a keyframe one full turn (2 pi) past the
/// previous one makes a full rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    /// Path time of this keyframe, 0 to 1, increasing.
    pub at: f64,
    pub u: f64,
    pub v: f64,
    pub distance: f64,
    pub min_distance: f64,
    pub heading: f64,
    pub tilt: f64,
}

const TAU: f64 = std::f64::consts::TAU;

const fn key(
    at: f64,
    u: f64,
    v: f64,
    distance: f64,
    min_distance: f64,
    heading: f64,
    tilt: f64,
) -> Keyframe {
    Keyframe {
        at,
        u,
        v,
        distance,
        min_distance,
        heading,
        tilt,
    }
}

/// The path. Tilts stay within the camera's 70 degree limit (1.2217 rad).
pub const KEYFRAMES: &[Keyframe] = &[
    // 1. Whole city.
    key(0.00, 0.50, 0.50, 1.60, 400.0, 0.0, 0.30),
    key(0.06, 0.50, 0.50, 1.50, 400.0, 0.2, 0.35),
    // 2. One district.
    key(0.18, 0.35, 0.40, 0.18, 150.0, 0.5, 0.70),
    // 3. Module level.
    key(0.28, 0.33, 0.42, 0.035, 60.0, 0.8, 0.95),
    // 4. Street level.
    key(0.36, 0.33, 0.43, 0.0, 12.0, 1.0, 1.15),
    // 5. Low pass across several districts, west to east.
    key(0.42, 0.40, 0.45, 0.0, 25.0, 1.4, 1.20),
    key(0.50, 0.55, 0.50, 0.0, 25.0, 1.6, 1.20),
    key(0.58, 0.70, 0.55, 0.0, 25.0, 1.8, 1.20),
    // 6. Climb to mid height, then one full turn there.
    key(0.66, 0.65, 0.55, 0.08, 150.0, 2.0, 0.90),
    key(0.84, 0.65, 0.55, 0.08, 150.0, 2.0 + TAU, 0.90),
    // 7. Climb back out.
    key(1.00, 0.50, 0.50, 1.60, 400.0, 2.4 + TAU, 0.30),
];

/// `3t^2 - 2t^3`: eases in and out of every keyframe.
fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Fourth root, from two exactly rounded square roots.
fn root4(x: f64) -> f64 {
    x.sqrt().sqrt()
}

impl Keyframe {
    fn distance_cells(&self, side: f64) -> f64 {
        (self.distance * side).max(self.min_distance)
    }
}

/// The pose at path time `t` (clamped to 0..=1) over a city of `extent`.
///
/// Position, heading and tilt are eased between keyframes; distance is
/// interpolated in fourth-root space, which zooms at a near-constant
/// apparent speed without `exp` or `ln`.
#[must_use]
pub fn pose_at(extent: (u32, u32), t: f64) -> CameraPose {
    let (w, h) = (f64::from(extent.0.max(1)), f64::from(extent.1.max(1)));
    let side = w.max(h);
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    let i = KEYFRAMES
        .windows(2)
        .position(|k| t <= k[1].at)
        .unwrap_or(KEYFRAMES.len() - 2);
    let (a, b) = (&KEYFRAMES[i], &KEYFRAMES[i + 1]);
    let s = smooth(((t - a.at) / (b.at - a.at)).clamp(0.0, 1.0));
    let q = lerp(
        root4(a.distance_cells(side)),
        root4(b.distance_cells(side)),
        s,
    );
    let q2 = q * q;
    CameraPose {
        target: [lerp(a.u, b.u, s) * w, -lerp(a.v, b.v, s) * h],
        distance: q2 * q2,
        heading: lerp(a.heading, b.heading, s),
        tilt: lerp(a.tilt, b.tilt, s),
    }
}

/// The pose for frame `frame` of `frames`: path time `frame / (frames - 1)`,
/// so the first frame is the start of the path and the last its end.
#[must_use]
pub fn pose(extent: (u32, u32), frame: u32, frames: u32) -> CameraPose {
    let t = if frames <= 1 {
        0.0
    } else {
        f64::from(frame) / f64::from(frames - 1)
    };
    pose_at(extent, t)
}

/// Every pose of a run of `frames` frames.
#[must_use]
pub fn poses(extent: (u32, u32), frames: u32) -> Vec<CameraPose> {
    (0..frames).map(|i| pose(extent, i, frames)).collect()
}

/// FNV-1a over the bit patterns of every field, in order. Written into
/// benchmark reports so runs can be checked to have flown the same path.
#[must_use]
pub fn path_hash(poses: &[CameraPose]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in poses {
        for v in [p.target[0], p.target[1], p.distance, p.heading, p.tilt] {
            for byte in v.to_bits().to_le_bytes() {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_are_ordered_and_in_range() {
        assert_eq!(KEYFRAMES.first().unwrap().at, 0.0);
        assert_eq!(KEYFRAMES.last().unwrap().at, 1.0);
        for k in KEYFRAMES.windows(2) {
            assert!(k[0].at < k[1].at);
        }
        for k in KEYFRAMES {
            assert!((0.0..=1.0).contains(&k.u) && (0.0..=1.0).contains(&k.v));
            assert!((0.0..=1.2217).contains(&k.tilt), "{k:?}");
            assert!(k.min_distance >= 1.0);
        }
    }

    #[test]
    fn endpoints_hit_the_first_and_last_keyframe() {
        let ext = (1000, 500);
        let first = pose(ext, 0, 3600);
        assert_eq!(first.target, [500.0, -250.0]);
        assert!((first.distance - 1600.0).abs() < 1e-9);
        let last = pose(ext, 3599, 3600);
        assert!((last.heading - (2.4 + TAU)).abs() < 1e-12);
        assert_eq!(pose(ext, 0, 1), first);
        assert_eq!(pose_at(ext, f64::NAN), first);
        assert_eq!(pose_at(ext, 2.0), last);
    }

    #[test]
    fn street_level_has_an_absolute_floor() {
        for ext in [(64, 64), (4000, 4000)] {
            let p = pose_at(ext, 0.36);
            assert!((p.distance - 12.0).abs() < 1e-9, "{ext:?}: {p:?}");
        }
    }

    #[test]
    fn full_turn_at_mid_height() {
        let a = pose_at((4000, 4000), 0.66);
        let b = pose_at((4000, 4000), 0.84);
        assert!((b.heading - a.heading - TAU).abs() < 1e-12);
        assert_eq!(a.distance, b.distance);
    }

    #[test]
    fn poses_stay_finite_and_inside_the_city() {
        for ext in [(0, 0), (1, 1), (5000, 3000)] {
            let (w, h) = (f64::from(ext.0.max(1)), f64::from(ext.1.max(1)));
            for p in poses(ext, 3600) {
                assert!(p.distance.is_finite() && p.distance >= 1.0, "{p:?}");
                assert!((0.0..=w).contains(&p.target[0]), "{p:?}");
                assert!((-h..=0.0).contains(&p.target[1]), "{p:?}");
                assert!((0.0..=1.2217).contains(&p.tilt));
            }
        }
    }

    #[test]
    fn path_is_a_pure_function_of_the_frame_index() {
        let a = poses((3000, 2000), 600);
        let b: Vec<_> = (0..600).rev().map(|i| pose((3000, 2000), i, 600)).collect();
        let b: Vec<_> = b.into_iter().rev().collect();
        assert_eq!(a, b);
        assert_eq!(path_hash(&a), path_hash(&b));
        assert_ne!(path_hash(&a), path_hash(&poses((3000, 2001), 600)));
    }

    #[test]
    fn path_hash_is_pinned() {
        // The bit pattern of every pose of the gate run over a fixed extent.
        // A change here means every report flies a different path: say so
        // in the pull request and update both the constant and the docs.
        let h = path_hash(&poses((4096, 4096), DEFAULT_FRAMES));
        assert_eq!(h, PINNED, "path hash is {h:#018x}");
    }

    const PINNED: u64 = 0x11d5_fe04_8ec3_6859;
}
