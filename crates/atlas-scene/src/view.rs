//! What the camera sees, in plain `f64` arrays so this crate needs no maths
//! library: the eye, the frustum planes and the pixel scale.

/// An axis-aligned box in world cells (x east, y north, z up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Aabb {
    /// A box that contains nothing; `union` with it is the identity.
    pub const EMPTY: Aabb = Aabb {
        min: [f64::INFINITY; 3],
        max: [f64::NEG_INFINITY; 3],
    };

    #[must_use]
    pub fn is_empty(&self) -> bool {
        (0..3).any(|i| self.min[i] > self.max[i])
    }

    #[must_use]
    pub fn union(&self, o: &Aabb) -> Aabb {
        let mut r = *self;
        for i in 0..3 {
            r.min[i] = r.min[i].min(o.min[i]);
            r.max[i] = r.max[i].max(o.max[i]);
        }
        r
    }

    #[must_use]
    pub fn contains(&self, o: &Aabb) -> bool {
        o.is_empty() || (0..3).all(|i| self.min[i] <= o.min[i] && o.max[i] <= self.max[i])
    }
}

/// How a box lies against the frustum.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Outside,
    Partial,
    Inside,
}

/// How the view-projection matrix given to [`View::from_view_proj`]
/// projects: perspective (the 3D map) or orthographic (the 2D map, SDD
/// 17.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewProjection {
    #[default]
    Perspective,
    Orthographic,
}

/// The camera as selection needs it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Eye position, world cells.
    pub eye: [f64; 3],
    /// Inward-facing planes `(a, b, c, d)`: a point is inside when
    /// `a x + b y + c z + d >= 0` for every plane. Left, right, bottom, top,
    /// then the two depth planes.
    pub planes: [[f64; 4]; 6],
    /// Pixels per radian at the centre of the view: a length `l` seen at
    /// distance `r` covers about `l / r * px_per_rad` pixels.
    pub px_per_rad: f64,
    /// Viewport size in physical pixels (decision 0002), width then height.
    pub viewport: [f64; 2],
    /// The ground point (z = 0) under the screen centre, if the centre ray
    /// meets the ground in front of the camera.
    centre: Option<[f64; 3]>,
    /// Orthographic only: the pixels per cell everywhere in view, and the
    /// unit view direction.
    ortho: Option<Ortho>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ortho {
    px_per_cell: f64,
    dir: [f64; 3],
}

impl View {
    /// From a world-space view-projection matrix in column-major order
    /// (`m[column][row]`, as glam's `to_cols_array_2d` gives it), with wgpu
    /// clip conventions (depth 0 to 1), the eye, the viewport height in
    /// physical pixels, the vertical field of view in radians and the kind
    /// of projection.
    ///
    /// Works for normal and reversed depth, finite or infinite far plane.
    /// In an orthographic view the scale is the same everywhere: it is read
    /// from the matrix, and [`View::px_per_cell`] ignores the distance.
    /// `fov_y` then only sets [`View::px_per_rad`], so that
    /// [`View::scale_distance`] is the perspective distance with the same
    /// scale. The viewport width is not an argument:
    /// it follows from the projection's aspect ratio (the ratio of the
    /// lengths of the matrix's clip x and clip y rows, which the view
    /// rotation leaves unchanged).
    #[must_use]
    pub fn from_view_proj(
        m: [[f64; 4]; 4],
        eye: [f64; 3],
        viewport_h: f64,
        fov_y: f64,
        projection: ViewProjection,
    ) -> View {
        let row = |i: usize| [m[0][i], m[1][i], m[2][i], m[3][i]];
        let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
        let viewport_h = viewport_h.max(1.0);
        let norm3 = |r: [f64; 4]| (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
        let (n0, n1) = (norm3(r0), norm3(r1));
        let viewport_w = if n0 > 0.0 && n1.is_finite() {
            viewport_h * n1 / n0
        } else {
            viewport_h
        };
        // The screen centre is clip x = 0 and clip y = 0. On the ground
        // (z = 0) that is two linear equations in x and y.
        let det = r0[0] * r1[1] - r0[1] * r1[0];
        let centre = if det.abs() > 1e-12 * (n0 * n1).max(f64::MIN_POSITIVE) {
            let x = (-r0[3] * r1[1] + r0[1] * r1[3]) / det;
            let y = (-r0[0] * r1[3] + r0[3] * r1[0]) / det;
            // In front of the camera: clip w positive.
            let w = r3[0] * x + r3[1] * y + r3[3];
            (w > 0.0 && x.is_finite() && y.is_finite()).then_some([x, y, 0.0])
        } else {
            None
        };
        let add = |a: [f64; 4], b: [f64; 4], s: f64| {
            [
                a[0] + s * b[0],
                a[1] + s * b[1],
                a[2] + s * b[2],
                a[3] + s * b[3],
            ]
        };
        // Both depth planes, z >= 0 and z <= w. With an infinite projection
        // one of them has a zero normal and a positive constant, so it holds
        // everywhere and costs nothing to test.
        let mut planes = [
            add(r3, r0, 1.0),
            add(r3, r0, -1.0),
            add(r3, r1, 1.0),
            add(r3, r1, -1.0),
            r2,
            add(r3, r2, -1.0),
        ];
        for p in &mut planes {
            let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            if len > 0.0 {
                for v in p.iter_mut() {
                    *v /= len;
                }
            }
        }
        // Orthographic: clip y changes by |row 1| per cell across the
        // screen, and NDC spans the viewport height over 2. The view
        // direction is across both screen rows, pointing to rising depth
        // when depth is normal and falling depth when reversed; only its
        // axis is used, so the sign does not matter.
        let ortho = (projection == ViewProjection::Orthographic && n1 > 0.0).then(|| {
            let c = [
                r0[1] * r1[2] - r0[2] * r1[1],
                r0[2] * r1[0] - r0[0] * r1[2],
                r0[0] * r1[1] - r0[1] * r1[0],
            ];
            let len = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            let dir = if len > 0.0 {
                [c[0] / len, c[1] / len, c[2] / len]
            } else {
                [0.0, 0.0, -1.0]
            };
            Ortho {
                px_per_cell: n1 * viewport_h * 0.5,
                dir,
            }
        });
        View {
            eye,
            planes,
            px_per_rad: viewport_h / (2.0 * (fov_y * 0.5).tan()),
            viewport: [viewport_w, viewport_h],
            centre,
            ortho,
        }
    }

    /// Whether the view is orthographic (the 2D map).
    #[must_use]
    pub fn is_orthographic(&self) -> bool {
        self.ortho.is_some()
    }

    /// The perspective distance with the scale of an orthographic view, or
    /// `None` for a perspective view.
    #[must_use]
    pub fn scale_distance(&self) -> Option<f64> {
        self.ortho.map(|o| self.px_per_rad / o.px_per_cell)
    }

    /// The cosine of the angle between the line of sight to `p` and the
    /// vertical: 1 looking straight down or up, 0 looking level. In an
    /// orthographic view every line of sight is parallel to the view
    /// direction.
    #[must_use]
    pub fn sight_cos(&self, p: [f64; 3]) -> f64 {
        if let Some(o) = self.ortho {
            return o.dir[2].abs().min(1.0);
        }
        let d = self.distance_to(p);
        if d > 0.0 {
            ((p[2] - self.eye[2]) / d).abs().min(1.0)
        } else {
            0.0
        }
    }

    /// The ground point (z = 0) under the screen centre, or `None` when the
    /// view's centre does not meet the ground in front of the camera.
    #[must_use]
    pub fn ground_centre(&self) -> Option<[f64; 3]> {
        self.centre
    }

    /// Distance from the eye to `p`.
    #[must_use]
    pub fn distance_to(&self, p: [f64; 3]) -> f64 {
        let d = [p[0] - self.eye[0], p[1] - self.eye[1], p[2] - self.eye[2]];
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }

    /// Whether the point `p` is inside the frustum.
    #[must_use]
    pub fn contains_point(&self, p: [f64; 3]) -> bool {
        self.planes
            .iter()
            .all(|q| q[0] * p[0] + q[1] * p[1] + q[2] * p[2] + q[3] >= 0.0)
    }

    /// Where `b` lies against the frustum. Empty boxes are outside.
    #[must_use]
    pub fn classify(&self, b: &Aabb) -> Visibility {
        if b.is_empty() {
            return Visibility::Outside;
        }
        let mut inside = true;
        for p in &self.planes {
            // Corner farthest along the normal, and the one farthest against.
            let mut far = p[3];
            let mut near = p[3];
            for i in 0..3 {
                if p[i] >= 0.0 {
                    far += p[i] * b.max[i];
                    near += p[i] * b.min[i];
                } else {
                    far += p[i] * b.min[i];
                    near += p[i] * b.max[i];
                }
            }
            if far < 0.0 {
                return Visibility::Outside;
            }
            if near < 0.0 {
                inside = false;
            }
        }
        if inside {
            Visibility::Inside
        } else {
            Visibility::Partial
        }
    }

    /// Distance from the eye to the nearest and farthest point of `b`. In
    /// an orthographic view, where size on screen does not depend on
    /// distance, both are [`View::scale_distance`].
    #[must_use]
    pub fn distance_range(&self, b: &Aabb) -> (f64, f64) {
        if let Some(d) = self.scale_distance() {
            return (d, d);
        }
        let mut near2 = 0.0;
        let mut far2 = 0.0;
        for i in 0..3 {
            let e = self.eye[i];
            let d = if e < b.min[i] {
                b.min[i] - e
            } else if e > b.max[i] {
                e - b.max[i]
            } else {
                0.0
            };
            near2 += d * d;
            let f = (e - b.min[i]).abs().max((b.max[i] - e).abs());
            far2 += f * f;
        }
        (near2.sqrt(), far2.sqrt())
    }

    /// Pixels covered by one cell at distance `d` (clamped to half a cell so
    /// a box around the eye stays finite). The same at every distance in an
    /// orthographic view.
    #[must_use]
    pub fn px_per_cell(&self, d: f64) -> f64 {
        if let Some(o) = self.ortho {
            return o.px_per_cell;
        }
        self.px_per_rad / d.max(0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera at (0, 0, 10) looking straight down -z with a 90 degree
    /// field of view and a square viewport, infinite reversed depth.
    fn down_view() -> View {
        // view: x right, y up, looking along -z: identity rotation, then
        // translate by -eye. proj (reversed infinite, near 1, f = 1):
        // clip = (x, y, near, -z_view).
        let near = 1.0;
        // Columns of proj * view where view = translate(0,0,-10).
        let m = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, near, 10.0],
        ];
        View::from_view_proj(
            m,
            [0.0, 0.0, 10.0],
            100.0,
            std::f64::consts::FRAC_PI_2,
            ViewProjection::Perspective,
        )
    }

    fn cube(c: [f64; 3], h: f64) -> Aabb {
        Aabb {
            min: [c[0] - h, c[1] - h, c[2] - h],
            max: [c[0] + h, c[1] + h, c[2] + h],
        }
    }

    #[test]
    fn classifies_against_a_known_frustum() {
        let v = down_view();
        // At z = 0 (10 below the eye) the view spans x, y in -10..10.
        assert_eq!(v.classify(&cube([0.0, 0.0, 0.0], 1.0)), Visibility::Inside);
        assert_eq!(
            v.classify(&cube([10.0, 0.0, 0.0], 1.0)),
            Visibility::Partial
        );
        assert_eq!(
            v.classify(&cube([30.0, 0.0, 0.0], 1.0)),
            Visibility::Outside
        );
        // Behind the eye.
        assert_eq!(
            v.classify(&cube([0.0, 0.0, 20.0], 1.0)),
            Visibility::Outside
        );
        assert_eq!(v.classify(&Aabb::EMPTY), Visibility::Outside);
        // A huge box around everything is partial, never outside.
        assert_eq!(v.classify(&cube([0.0; 3], 1e6)), Visibility::Partial);
    }

    #[test]
    fn distances_and_scale() {
        let v = down_view();
        let (n, f) = v.distance_range(&cube([0.0, 0.0, 0.0], 1.0));
        assert!((n - 9.0).abs() < 1e-12);
        assert!((f - (11.0f64 * 11.0 + 2.0).sqrt()).abs() < 1e-12);
        // 100 px over 90 degrees: px_per_rad = 50.
        assert!((v.px_per_rad - 50.0).abs() < 1e-9);
        assert_eq!(v.viewport, [100.0, 100.0]);
        let c = v.ground_centre().unwrap();
        assert!(c.iter().all(|x| x.abs() < 1e-12), "{c:?}");
        assert!((v.distance_to(c) - 10.0).abs() < 1e-12);
        assert!(v.contains_point([0.0, 0.0, 0.0]) && !v.contains_point([30.0, 0.0, 0.0]));
        assert!((v.px_per_cell(10.0) - 5.0).abs() < 1e-9);
    }

    /// Looking straight up from (0, 0, 10): the centre ray never meets the
    /// ground in front of the camera.
    #[test]
    fn no_ground_centre_when_looking_up() {
        // view: x, -y, -(z - 10); reversed infinite projection, near 1:
        // clip = (x, -y, 1, z - 10).
        let m = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, -10.0],
        ];
        let v = View::from_view_proj(
            m,
            [0.0, 0.0, 10.0],
            100.0,
            std::f64::consts::FRAC_PI_2,
            ViewProjection::Perspective,
        );
        assert_eq!(v.ground_centre(), None);
        assert!(v.contains_point([0.0, 0.0, 20.0]) && !v.contains_point([0.0, 0.0, 0.0]));
    }

    /// An orthographic camera at (0, 0, 10) looking straight down, seeing
    /// x and y in -20..20 on a 100-pixel square viewport, reversed depth
    /// from 0 (z = 10) to 20 (z = -10).
    fn ortho_down_view() -> View {
        // clip = (x / 20, y / 20, 1 - (10 - z) / 20, 1).
        let m = [
            [0.05, 0.0, 0.0, 0.0],
            [0.0, 0.05, 0.0, 0.0],
            [0.0, 0.0, 0.05, 0.0],
            [0.0, 0.0, 0.5, 1.0],
        ];
        View::from_view_proj(
            m,
            [0.0, 0.0, 10.0],
            100.0,
            std::f64::consts::FRAC_PI_2,
            ViewProjection::Orthographic,
        )
    }

    #[test]
    fn orthographic_scale_is_constant() {
        let v = ortho_down_view();
        assert!(v.is_orthographic() && !down_view().is_orthographic());
        // 40 cells over 100 px.
        for d in [0.1, 1.0, 10.0, 1e6] {
            assert!((v.px_per_cell(d) - 2.5).abs() < 1e-12, "{d}");
        }
        // px_per_rad is 50, so the same scale in perspective is at 20.
        assert!((v.scale_distance().unwrap() - 20.0).abs() < 1e-9);
        assert_eq!(down_view().scale_distance(), None);
        let (n, f) = v.distance_range(&cube([15.0, 3.0, 0.0], 1.0));
        assert!((n - 20.0).abs() < 1e-9 && (f - 20.0).abs() < 1e-9);
        assert_eq!(v.viewport, [100.0, 100.0]);
        let c = v.ground_centre().unwrap();
        assert!(c.iter().all(|x| x.abs() < 1e-12), "{c:?}");
        // Straight down, wherever the point is.
        assert!((v.sight_cos([15.0, -12.0, 3.0]) - 1.0).abs() < 1e-12);
        assert!((down_view().sight_cos([10.0, 0.0, 0.0]) - 10.0 / 200f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn orthographic_frustum_has_parallel_sides() {
        let v = ortho_down_view();
        // The same footprint at the ground and 9 cells up.
        for z in [0.0, 9.0] {
            assert_eq!(v.classify(&cube([0.0, 0.0, z], 0.5)), Visibility::Inside);
            assert_eq!(v.classify(&cube([20.0, 0.0, z], 0.5)), Visibility::Partial);
            assert_eq!(v.classify(&cube([21.0, 0.0, z], 0.4)), Visibility::Outside);
        }
        // Above the eye's near plane and below the far one.
        assert_eq!(
            v.classify(&cube([0.0, 0.0, 12.0], 1.0)),
            Visibility::Outside
        );
        assert_eq!(
            v.classify(&cube([0.0, 0.0, -12.0], 1.0)),
            Visibility::Outside
        );
    }

    #[test]
    fn aabb_union_and_contains() {
        let a = cube([0.0; 3], 1.0);
        let b = cube([3.0, 0.0, 0.0], 1.0);
        let u = a.union(&b);
        assert!(u.contains(&a) && u.contains(&b) && !a.contains(&b));
        assert_eq!(Aabb::EMPTY.union(&a), a);
        assert!(Aabb::EMPTY.is_empty());
    }
}
