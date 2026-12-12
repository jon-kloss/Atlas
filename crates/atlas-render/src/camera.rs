//! The map camera.
//!
//! World space: x east, y north, z up, in city cells (one cell is the
//! footprint of the smallest file and also the unit of height, SDD 4.3).
//! Everything here is `f64`; the GPU only sees positions relative to the eye,
//! in `f32`, so precision holds however far the camera is from the origin
//! (SDD 18.5).

use glam::camera::rh::{proj::directx as proj32, view as view32};
use glam::dcamera::rh::{proj::directx as proj64, view as view64};
use glam::{DMat4, DVec2, DVec3, Mat4, Vec3};

/// Closest the eye may get to the target, in cells.
pub const MIN_DISTANCE: f64 = 1.0;
/// Farthest the eye may get from the target, in cells.
pub const MAX_DISTANCE: f64 = 1.0e7;
/// Steepest tilt away from looking straight down, in radians (70 degrees).
pub const MAX_TILT: f64 = 70.0 * std::f64::consts::PI / 180.0;
/// In [`Projection::TopDown`] the eye sits this many cells above the target
/// whatever the zoom (an orthographic view does not depend on it), and the
/// depth range covers world heights from minus to plus this, well past the
/// 40-cell tallest building (SDD 4.3), so a city caught mid-transition is
/// never clipped. A fixed height keeps camera-relative heights small in
/// `f32`, so the small depth steps between plates, blocks and buildings
/// survive at any zoom.
pub const TOP_DOWN_DEPTH: f64 = 256.0;

/// How the camera projects the world (SDD 17.4 "2D mode").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Projection {
    /// The 3D view: a perspective camera at `tilt` from straight down.
    #[default]
    Perspective,
    /// The 2D map: an orthographic camera looking straight down. Tilt is
    /// treated as 0 (the stored value is kept for the way back); heading
    /// still turns the map. The ground scale at the target equals the
    /// perspective scale at the same `distance` and `fov_y`, so switching
    /// does not jump in zoom.
    TopDown,
}

/// An orbiting map camera looking at a point on the ground.
///
/// - `target`: the ground point at the centre of the view, in cells.
/// - `distance`: eye to target, in cells.
/// - `heading`: compass direction the camera faces, radians clockwise from
///   north.
/// - `tilt`: radians away from looking straight down (0 is a plan view).
/// - `fov_y`: vertical field of view, radians.
/// - `viewport`: surface size in physical pixels.
/// - `projection`: perspective (3D) or orthographic top-down (2D).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapCamera {
    pub target: DVec2,
    pub distance: f64,
    pub heading: f64,
    pub tilt: f64,
    pub fov_y: f64,
    pub viewport: DVec2,
    pub projection: Projection,
}

impl Default for MapCamera {
    fn default() -> Self {
        Self {
            target: DVec2::ZERO,
            distance: 100.0,
            heading: 0.0,
            tilt: 45f64.to_radians(),
            fov_y: 45f64.to_radians(),
            viewport: DVec2::new(1280.0, 720.0),
            projection: Projection::Perspective,
        }
    }
}

/// The camera's orthonormal frame in world space.
struct Frame {
    eye: DVec3,
    forward: DVec3,
    up: DVec3,
    right: DVec3,
}

impl MapCamera {
    /// Sets the viewport size in physical pixels. A zero dimension is stored
    /// as one pixel so the aspect ratio stays finite.
    pub fn set_viewport(&mut self, width: u32, height: u32) {
        self.viewport = DVec2::new(f64::from(width.max(1)), f64::from(height.max(1)));
    }

    /// The viewport with each side at least one pixel, so the field being
    /// set to zero directly never produces NaN.
    fn vp(&self) -> DVec2 {
        self.viewport.max(DVec2::ONE)
    }

    fn aspect(&self) -> f64 {
        let vp = self.vp();
        vp.x / vp.y
    }

    /// Near plane distance. The far plane is at infinity (reversed Z).
    fn near(&self) -> f64 {
        (self.distance * 0.01).max(0.05)
    }

    /// Unit vector of the heading on the ground plane.
    fn heading_dir(&self) -> DVec2 {
        DVec2::new(self.heading.sin(), self.heading.cos())
    }

    /// The tilt the view uses: the stored one, or 0 in [`Projection::TopDown`].
    #[must_use]
    pub fn effective_tilt(&self) -> f64 {
        match self.projection {
            Projection::Perspective => self.tilt,
            Projection::TopDown => 0.0,
        }
    }

    fn is_top_down(&self) -> bool {
        self.projection == Projection::TopDown
    }

    /// Half the height of the orthographic view volume, in cells: the
    /// perspective half-height at the target.
    fn ortho_half_height(&self) -> f64 {
        self.distance * (self.fov_y * 0.5).tan()
    }

    /// Orthographic depth planes, eye to plane, as (near, far): world
    /// heights from `TOP_DOWN_DEPTH` down to `-TOP_DOWN_DEPTH`.
    fn ortho_depths(&self) -> (f64, f64) {
        (0.0, 2.0 * TOP_DOWN_DEPTH)
    }

    fn frame(&self) -> Frame {
        let h = self.heading_dir().extend(0.0);
        let (sin_t, cos_t) = self.effective_tilt().sin_cos();
        let forward = h * sin_t - DVec3::Z * cos_t;
        let up = h * cos_t + DVec3::Z * sin_t;
        let right = forward.cross(up);
        let eye_distance = if self.is_top_down() {
            TOP_DOWN_DEPTH
        } else {
            self.distance
        };
        let eye = self.target.extend(0.0) - forward * eye_distance;
        Frame {
            eye,
            forward,
            up,
            right,
        }
    }

    /// The eye position in world space: `distance` from the target in
    /// perspective, [`TOP_DOWN_DEPTH`] above it in [`Projection::TopDown`].
    #[must_use]
    pub fn eye(&self) -> DVec3 {
        self.frame().eye
    }

    /// The view-projection matrix for positions relative to the returned
    /// origin (the eye), and that origin in `f64`.
    ///
    /// Reversed Z with an infinite far plane: depth 1.0 is the near plane and
    /// 0.0 is infinitely far, so the depth test is `Greater` and the depth
    /// buffer clears to 0.0.
    #[must_use]
    pub fn view_proj_relative(&self) -> (Mat4, DVec3) {
        let f = self.frame();
        // wgpu clip space: y up, depth 0..1, which is glam's DirectX convention.
        let view = view32::look_to_mat4(Vec3::ZERO, f.forward.as_vec3(), f.up.as_vec3());
        let proj = if self.is_top_down() {
            let hh = self.ortho_half_height();
            let hw = hh * self.aspect();
            let (near, far) = self.ortho_depths();
            // Reversed Z: the far plane is passed as near and the other way
            // round, so depth 1 is nearest, as in the perspective view.
            proj32::orthographic(
                -hw as f32,
                hw as f32,
                -hh as f32,
                hh as f32,
                far as f32,
                near as f32,
            )
        } else {
            proj32::perspective_infinite_reverse(
                self.fov_y as f32,
                self.aspect() as f32,
                self.near() as f32,
            )
        };
        (proj * view, f.eye)
    }

    /// The full `f64` view-projection matrix in absolute world coordinates.
    /// Reference math for tests and CPU-side picking; never sent to the GPU.
    #[must_use]
    pub fn view_proj_f64(&self) -> DMat4 {
        let f = self.frame();
        let view = view64::look_to_mat4(f.eye, f.forward, f.up);
        let proj = if self.is_top_down() {
            let hh = self.ortho_half_height();
            let hw = hh * self.aspect();
            let (near, far) = self.ortho_depths();
            proj64::orthographic(-hw, hw, -hh, hh, far, near)
        } else {
            proj64::perspective_infinite_reverse(self.fov_y, self.aspect(), self.near())
        };
        proj * view
    }

    /// Projects a world point to physical-pixel screen coordinates (origin top
    /// left, y down) with `f64` math. `None` when the point is behind the eye.
    #[must_use]
    pub fn project(&self, world: DVec3) -> Option<DVec2> {
        let clip = self.view_proj_f64() * world.extend(1.0);
        if clip.w <= 0.0 {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        let vp = self.vp();
        Some(DVec2::new(
            (ndc.x + 1.0) * 0.5 * vp.x,
            (1.0 - ndc.y) * 0.5 * vp.y,
        ))
    }

    /// World-space direction of the ray through a screen point in physical
    /// pixels, from the eye in perspective. Not normalised. In
    /// [`Projection::TopDown`] every ray points straight down; use
    /// [`MapCamera::screen_ray_from`] for where it starts.
    #[must_use]
    pub fn screen_ray(&self, screen: DVec2) -> DVec3 {
        self.screen_ray_from(screen).1
    }

    /// The ray through a screen point in physical pixels: its origin and
    /// its (not normalised) direction. In perspective the origin is the eye;
    /// in [`Projection::TopDown`] it is the point at the eye's height above
    /// the screen point and the direction is the view direction.
    #[must_use]
    pub fn screen_ray_from(&self, screen: DVec2) -> (DVec3, DVec3) {
        let f = self.frame();
        let vp = self.vp();
        let ndc_x = 2.0 * screen.x / vp.x - 1.0;
        let ndc_y = 1.0 - 2.0 * screen.y / vp.y;
        let tan_half = (self.fov_y * 0.5).tan();
        let across = f.right * (ndc_x * tan_half * self.aspect()) + f.up * (ndc_y * tan_half);
        if self.is_top_down() {
            (f.eye + across * self.distance, f.forward)
        } else {
            (f.eye, f.forward + across)
        }
    }

    /// The ground point (z = 0) under a screen point, or `None` when the ray
    /// does not reach the ground (at or above the horizon).
    #[must_use]
    pub fn ground_point(&self, screen: DVec2) -> Option<DVec2> {
        let (origin, dir) = self.screen_ray_from(screen);
        if dir.z >= -1e-9 {
            return None;
        }
        let s = -origin.z / dir.z;
        Some((origin + dir * s).truncate())
    }

    /// World cells per physical pixel at the target, the same in both
    /// projections.
    #[must_use]
    pub fn cells_per_pixel(&self) -> f64 {
        2.0 * self.distance * (self.fov_y * 0.5).tan() / self.vp().y
    }

    /// Drags the map so the ground point under `from` ends up under `to`.
    /// Near the horizon, where a point has no ground under it, it falls back
    /// to moving by the scale at the target.
    pub fn pan_screen(&mut self, from: DVec2, to: DVec2) {
        if !(from.is_finite() && to.is_finite()) {
            return;
        }
        match (self.ground_point(from), self.ground_point(to)) {
            (Some(a), Some(b)) => self.target += a - b,
            _ => {
                let d = (to - from) * self.cells_per_pixel();
                self.pan_view(-d.x, d.y);
            }
        }
    }

    /// Moves the target along the ground, `right` cells to the camera's right
    /// and `forward` cells in the direction it faces.
    pub fn pan_view(&mut self, right: f64, forward: f64) {
        if !(right.is_finite() && forward.is_finite()) {
            return;
        }
        let h = self.heading_dir();
        let r = DVec2::new(h.y, -h.x);
        self.target += r * right + h * forward;
    }

    /// Multiplies the distance by `scale` (below 1 moves closer), clamped to
    /// [`MIN_DISTANCE`]..=[`MAX_DISTANCE`], keeping the ground point under
    /// `screen` fixed. Zooms about the centre when that point has no ground.
    pub fn zoom_about(&mut self, screen: DVec2, scale: f64) {
        if !(screen.is_finite() && scale.is_finite()) {
            return;
        }
        let before = self.ground_point(screen);
        self.distance = (self.distance * scale).clamp(MIN_DISTANCE, MAX_DISTANCE);
        if let (Some(before), Some(after)) = (before, self.ground_point(screen)) {
            self.target += before - after;
        }
    }

    /// Turns the camera about the target by `delta` radians, clockwise seen
    /// from above.
    pub fn rotate(&mut self, delta: f64) {
        if !delta.is_finite() {
            return;
        }
        self.heading = (self.heading + delta).rem_euclid(std::f64::consts::TAU);
    }

    /// Sets the tilt in radians, clamped to `0..=MAX_TILT`. Non-finite input is
    /// ignored, as it is by every other setter and gesture method.
    pub fn set_tilt(&mut self, tilt: f64) {
        if !tilt.is_finite() {
            return;
        }
        self.tilt = tilt.clamp(0.0, MAX_TILT);
    }

    /// Frames the ground rectangle `min..max` (cells) in the view, keeping
    /// heading and tilt. The distance is the same in both projections, and
    /// the orthographic view, which sees at least as much ground as the
    /// perspective one at tilt 0, contains the rectangle too.
    pub fn fit(&mut self, min: DVec2, max: DVec2) {
        if !(min.is_finite() && max.is_finite()) {
            return;
        }
        self.target = (min + max) * 0.5;
        let radius = ((max - min) * 0.5).length().max(MIN_DISTANCE);
        let half_y = self.fov_y * 0.5;
        let half_x = (half_y.tan() * self.aspect()).atan();
        let half = half_y.min(half_x);
        self.distance = (radius / half.sin() * 1.05).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }
}

/// `world - origin` computed in `f64` and only then narrowed to `f32`: the
/// one place where 64-bit world positions become GPU positions.
#[must_use]
pub fn camera_relative(world: DVec3, origin: DVec3) -> Vec3 {
    (world - origin).as_vec3()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;

    /// Screen position through the GPU path: `f32` matrix on camera-relative
    /// `f32` positions, exactly as the shader does it.
    fn project_gpu_path(cam: &MapCamera, batch_origin: DVec3, local: Vec3) -> DVec2 {
        let (vp, origin) = cam.view_proj_relative();
        let rel = camera_relative(batch_origin, origin) + local;
        let clip = vp * Vec4::new(rel.x, rel.y, rel.z, 1.0);
        let ndc = clip.truncate() / clip.w;
        DVec2::new(
            (f64::from(ndc.x) + 1.0) * 0.5 * cam.viewport.x,
            (1.0 - f64::from(ndc.y)) * 0.5 * cam.viewport.y,
        )
    }

    fn cameras() -> Vec<MapCamera> {
        let mut out = Vec::new();
        for projection in [Projection::Perspective, Projection::TopDown] {
            for &heading in &[0.0, 0.7, 2.5, 4.0] {
                for &tilt in &[0.0, 0.4, 1.0, MAX_TILT] {
                    out.push(MapCamera {
                        target: DVec2::new(123.0, -45.5),
                        distance: 250.0,
                        heading,
                        tilt,
                        projection,
                        ..MapCamera::default()
                    });
                }
            }
        }
        out
    }

    fn top_down() -> Vec<MapCamera> {
        cameras()
            .into_iter()
            .filter(|c| c.projection == Projection::TopDown)
            .collect()
    }

    #[test]
    fn target_projects_to_viewport_centre() {
        for cam in cameras() {
            let centre = cam.viewport * 0.5;
            let p = cam.project(cam.target.extend(0.0)).unwrap();
            assert!((p - centre).length() < 1e-6, "f64 {cam:?}: {p}");
            let g = project_gpu_path(&cam, cam.target.extend(0.0), Vec3::ZERO);
            assert!((g - centre).length() < 0.01, "f32 {cam:?}: {g}");
        }
    }

    #[test]
    fn screen_ray_inverts_projection() {
        for cam in cameras() {
            let screen = DVec2::new(400.0, 500.0);
            if let Some(g) = cam.ground_point(screen) {
                let back = cam.project(g.extend(0.0)).unwrap();
                assert!((back - screen).length() < 1e-6, "{cam:?}: {back}");
            }
        }
    }

    #[test]
    fn zoom_about_keeps_point_under_cursor_fixed() {
        for cam in cameras() {
            for &scale in &[0.5, 0.9, 1.25, 3.0] {
                let cursor = DVec2::new(310.0, 470.0);
                let mut c = cam;
                let before = c.ground_point(cursor).unwrap();
                c.zoom_about(cursor, scale);
                assert!((c.distance - cam.distance * scale).abs() < 1e-9);
                let after = c.project(before.extend(0.0)).unwrap();
                assert!(
                    (after - cursor).length() < 1e-6,
                    "{cam:?} scale {scale}: {after}"
                );
            }
        }
    }

    #[test]
    fn zero_viewport_field_stays_finite() {
        let mut c = MapCamera {
            viewport: DVec2::ZERO,
            ..MapCamera::default()
        };
        c.pan_screen(DVec2::ZERO, DVec2::new(5.0, 5.0));
        c.zoom_about(DVec2::ZERO, 0.5);
        assert!(c.target.is_finite() && c.distance.is_finite());
    }

    #[test]
    fn zoom_is_clamped() {
        let mut c = MapCamera::default();
        c.zoom_about(c.viewport * 0.5, 1e-9);
        assert_eq!(c.distance, MIN_DISTANCE);
        c.zoom_about(c.viewport * 0.5, 1e12);
        assert_eq!(c.distance, MAX_DISTANCE);
    }

    #[test]
    fn pan_screen_moves_ground_point_with_cursor() {
        for cam in cameras() {
            let mut c = cam;
            let from = DVec2::new(600.0, 400.0);
            let to = DVec2::new(700.0, 450.0);
            let grabbed = c.ground_point(from).unwrap();
            c.pan_screen(from, to);
            let now = c.project(grabbed.extend(0.0)).unwrap();
            assert!((now - to).length() < 1e-6, "{cam:?}: {now}");
        }
    }

    #[test]
    fn tilt_and_heading_are_clamped_and_wrapped() {
        let mut c = MapCamera::default();
        c.set_tilt(10.0);
        assert_eq!(c.tilt, MAX_TILT);
        c.set_tilt(-1.0);
        assert_eq!(c.tilt, 0.0);
        c.heading = 6.0;
        c.rotate(1.0);
        assert!((c.heading - (7.0 - std::f64::consts::TAU)).abs() < 1e-12);
        c.rotate(-7.5);
        assert!((0.0..std::f64::consts::TAU).contains(&c.heading));
    }

    #[test]
    fn plan_view_has_north_up_and_east_right() {
        let c = MapCamera {
            tilt: 0.0,
            heading: 0.0,
            ..MapCamera::default()
        };
        let centre = c.viewport * 0.5;
        let east = c.project(DVec3::new(10.0, 0.0, 0.0)).unwrap();
        let north = c.project(DVec3::new(0.0, 10.0, 0.0)).unwrap();
        assert!(east.x > centre.x && (east.y - centre.y).abs() < 1e-6);
        assert!(north.y < centre.y && (north.x - centre.x).abs() < 1e-6);
    }

    #[test]
    fn fit_contains_the_rectangle() {
        let mut c = MapCamera::default();
        let (min, max) = (DVec2::new(-50.0, 20.0), DVec2::new(350.0, 220.0));
        c.fit(min, max);
        for corner in [min, max, DVec2::new(min.x, max.y), DVec2::new(max.x, min.y)] {
            let p = c.project(corner.extend(0.0)).unwrap();
            assert!(p.x >= 0.0 && p.x <= c.viewport.x, "{p}");
            assert!(p.y >= 0.0 && p.y <= c.viewport.y, "{p}");
        }
    }

    /// A building one million cells from the origin projects with sub-pixel
    /// error through the camera-relative `f32` path, compared with `f64`
    /// reference math. The same scene through a naive absolute `f32` path is
    /// many pixels off, which shows the test is sensitive.
    #[test]
    fn far_from_origin_is_sub_pixel() {
        let far = 1_000_000.0;
        let batch_origin = DVec3::new(far, far, 0.0);
        let locals = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.25, 1.5, 0.0),
            Vec3::new(7.88, 6.12, 4.0),
            Vec3::new(-5.3, 2.7, 12.5),
        ];
        let mut worst_naive: f64 = 0.0;
        for cam in cameras() {
            let cam = MapCamera {
                target: DVec2::new(far + 2.3, far + 1.7),
                distance: 30.0,
                viewport: DVec2::new(2560.0, 1440.0),
                ..cam
            };
            let vp_abs = cam.view_proj_f64().as_mat4();
            for local in locals {
                let world = batch_origin + local.as_dvec3();
                let reference = cam.project(world).unwrap();
                let gpu = project_gpu_path(&cam, batch_origin, local);
                let err = (gpu - reference).length();
                assert!(err < 0.5, "{cam:?} {local}: error {err} px");

                let w = world.as_vec3();
                let clip = vp_abs * Vec4::new(w.x, w.y, w.z, 1.0);
                let ndc = clip.truncate() / clip.w;
                let naive = DVec2::new(
                    (f64::from(ndc.x) + 1.0) * 0.5 * cam.viewport.x,
                    (1.0 - f64::from(ndc.y)) * 0.5 * cam.viewport.y,
                );
                worst_naive = worst_naive.max((naive - reference).length());
            }
        }
        assert!(
            worst_naive > 2.0,
            "naive f32 path unexpectedly precise ({worst_naive} px)"
        );
    }

    /// In 2D every screen point has ground under it, and a ground point
    /// round-trips through `project` and `ground_point` within 1e-6 cells,
    /// at any heading, distance and stored tilt.
    #[test]
    fn top_down_ground_point_round_trips() {
        for base in top_down() {
            for &distance in &[MIN_DISTANCE, 37.0, 250.0, 1.0e5] {
                let cam = MapCamera { distance, ..base };
                for p in [
                    DVec2::new(123.0, -45.5),
                    DVec2::new(130.25, -40.0),
                    DVec2::new(100.0, -60.75),
                ] {
                    let p = p - DVec2::new(123.0, -45.5) + cam.target;
                    let p = cam.target + (p - cam.target) * (distance / 250.0);
                    let screen = cam.project(p.extend(0.0)).unwrap();
                    let back = cam.ground_point(screen).unwrap();
                    assert!((back - p).length() < 1e-6, "{cam:?} {p}: {back}");
                }
                for corner in [DVec2::ZERO, cam.viewport, DVec2::new(cam.viewport.x, 0.0)] {
                    assert!(cam.ground_point(corner).is_some(), "{cam:?} {corner}");
                }
            }
        }
    }

    /// 2D looks straight down whatever tilt is stored, with north up at
    /// heading 0, and a raised point projects where its footprint does.
    #[test]
    fn top_down_ignores_tilt_and_height() {
        for cam in top_down() {
            assert_eq!(cam.effective_tilt(), 0.0);
            let eye = cam.eye();
            assert!((eye.truncate() - cam.target).length() < 1e-9, "{cam:?}");
            assert!((eye.z - TOP_DOWN_DEPTH).abs() < 1e-9);
            let p = DVec3::new(130.0, -40.0, 0.0);
            let a = cam.project(p).unwrap();
            let b = cam.project(p + DVec3::Z * 40.0).unwrap();
            assert!((a - b).length() < 1e-9, "{cam:?}: {a} {b}");
        }
        let c = MapCamera {
            projection: Projection::TopDown,
            tilt: 1.0,
            ..MapCamera::default()
        };
        let centre = c.viewport * 0.5;
        let east = c.project(DVec3::new(10.0, 0.0, 0.0)).unwrap();
        let north = c.project(DVec3::new(0.0, 10.0, 0.0)).unwrap();
        assert!(east.x > centre.x && (east.y - centre.y).abs() < 1e-6);
        assert!(north.y < centre.y && (north.x - centre.x).abs() < 1e-6);
    }

    /// Heights from the ground to 40 cells and the transition's depth
    /// offsets land inside the depth range at every distance, nearer is
    /// deeper (reversed Z), and the GPU matrix agrees.
    #[test]
    fn top_down_depth_covers_city_heights() {
        for &distance in &[MIN_DISTANCE, 10.0, 1.0e4, MAX_DISTANCE] {
            let cam = MapCamera {
                projection: Projection::TopDown,
                distance,
                ..MapCamera::default()
            };
            let m = cam.view_proj_f64();
            let depth = |z: f64| {
                let c = m * cam.target.extend(z).extend(1.0);
                c.z / c.w
            };
            let mut last = -1.0;
            for z in [-1.0, 0.0, 0.01, 0.5, 40.0, 200.0] {
                let d = depth(z);
                assert!((0.0..=1.0).contains(&d), "distance {distance} z {z}: {d}");
                assert!(d > last, "distance {distance} z {z}: {d} <= {last}");
                last = d;
            }
            let (vp, eye) = cam.view_proj_relative();
            let gpu = |z: f64| {
                let rel = camera_relative(cam.target.extend(z), eye);
                let c = vp * rel.extend(1.0);
                c.z / c.w
            };
            assert!((f64::from(gpu(40.0)) - depth(40.0)).abs() < 1e-4);
            // The class depth steps of the flat map stay apart in f32.
            assert!(gpu(0.02) > gpu(0.01) && gpu(0.01) > gpu(0.0), "{distance}");
        }
    }

    /// Switching projection keeps the target and the on-screen scale at the
    /// target within 1%, at tilt 0 where the transition switches.
    #[test]
    fn switching_projection_keeps_target_and_scale() {
        for cam in cameras().into_iter().filter(|c| c.tilt == 0.0) {
            for &distance in &[MIN_DISTANCE, 250.0, 1.0e6] {
                let a = MapCamera {
                    distance,
                    projection: Projection::Perspective,
                    ..cam
                };
                let b = MapCamera {
                    projection: Projection::TopDown,
                    ..a
                };
                let centre = a.viewport * 0.5;
                for c in [a, b] {
                    let t = c.project(c.target.extend(0.0)).unwrap();
                    assert!((t - centre).length() < 1e-6, "{c:?}");
                }
                // One cell east of the target, and one cell north.
                for step in [DVec2::X, DVec2::Y] {
                    let pa = a.project((a.target + step).extend(0.0)).unwrap() - centre;
                    let pb = b.project((b.target + step).extend(0.0)).unwrap() - centre;
                    let ratio = pb.length() / pa.length();
                    assert!((ratio - 1.0).abs() < 0.01, "{cam:?} {distance}: {ratio}");
                }
                let px = 1.0 / a.cells_per_pixel();
                let pb = b.project((b.target + DVec2::X).extend(0.0)).unwrap() - centre;
                assert!((pb.length() / px - 1.0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn non_finite_input_leaves_camera_unchanged() {
        let base = MapCamera {
            target: DVec2::new(10.0, -3.0),
            heading: 1.0,
            ..MapCamera::default()
        };
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let v = DVec2::new(bad, 1.0);
            let ok = DVec2::new(5.0, 5.0);
            let mut c = base;
            c.set_tilt(bad);
            c.rotate(bad);
            c.pan_view(bad, 1.0);
            c.pan_view(1.0, bad);
            c.pan_screen(v, ok);
            c.pan_screen(ok, v);
            c.zoom_about(v, 0.5);
            c.zoom_about(ok, bad);
            c.fit(v, ok);
            c.fit(ok, v);
            assert_eq!(c, base, "input {bad}");
        }
    }
}
