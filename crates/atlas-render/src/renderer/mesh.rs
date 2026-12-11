//! The building meshes: one vertex buffer and one index buffer holding every
//! shape, with an index range per shape (SDD 18.5, "one instanced draw per
//! shape").
//!
//! Every mesh sits in the unit square (x east, y north, 0 to 1) and stands
//! from z = 0 to z = 1. The vertex shader scales x and y by the inset
//! building side and z by the lens height. No mesh has a bottom face.

use std::ops::Range;

use atlas_scene::{SHAPE_COUNT, Shape};
use bytemuck::{Pod, Zeroable};

/// [`MeshVertex::face`] bit: the vertex is on a top face (a roof). Hatching
/// is drawn there; facade floors (#107) only on the other faces.
pub(super) const FACE_TOP: u32 = 1;
/// [`MeshVertex::face`] bit: the vertex is on a hall's eaves, lowered by the
/// roof rise in the vertex shader so the ridge stays at the lens height.
pub(super) const FACE_EAVE: u32 = 2;

/// Sides of the drum.
const DRUM_SIDES: u32 = 16;
/// How far a slab reaches north-south, as a fraction of the inset side: a
/// slab is a plank, a tile fills its square (#104 assumption).
pub(super) const SLAB_DEPTH: f32 = 0.6;

/// One mesh vertex, 36 bytes. Layout matches locations 0 to 3 of `BuildingIn` in the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct MeshVertex {
    pub(super) position: [f32; 3],
    pub(super) normal: [f32; 3],
    /// Face coordinates, 0 to 1 across each face: x and y on a top face;
    /// along the wall and up on a side face. Drives hatching and ghost
    /// edges.
    pub(super) uv: [f32; 2],
    /// [`FACE_TOP`] and [`FACE_EAVE`] bits; 0 for a plain side face.
    pub(super) face: u32,
}

/// Which mesh a shape is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MeshKind {
    /// A box: towers, test towers (hatched in the shader), tiles, ghosts
    /// (edges only, in the shader) and merged blocks and plates.
    Box,
    /// A box with a shallow gabled roof, ridge running east-west.
    Hall,
    /// A 16-sided prism inscribed in the square.
    Drum,
    /// A box [`SLAB_DEPTH`] deep, centred north-south.
    Slab,
}

impl MeshKind {
    const ALL: [MeshKind; 4] = [
        MeshKind::Box,
        MeshKind::Hall,
        MeshKind::Drum,
        MeshKind::Slab,
    ];

    pub(super) const fn of(shape: Shape) -> MeshKind {
        match shape {
            Shape::Tower | Shape::TestTower | Shape::Tile | Shape::Ghost => MeshKind::Box,
            Shape::Hall => MeshKind::Hall,
            Shape::Drum => MeshKind::Drum,
            Shape::Slab => MeshKind::Slab,
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// Every mesh in one vertex and one index array.
pub(super) struct Meshes {
    pub(super) vertices: Vec<MeshVertex>,
    /// 16-bit, absolute into `vertices`: draws use base vertex 0, which
    /// WebGL2 needs.
    pub(super) indices: Vec<u16>,
    ranges: [Range<u32>; 4],
}

impl Meshes {
    pub(super) fn build() -> Meshes {
        let mut b = Builder::default();
        let ranges = MeshKind::ALL.map(|kind| {
            let start = b.indices.len() as u32;
            match kind {
                MeshKind::Box => b.cuboid(0.0, 1.0),
                MeshKind::Hall => b.hall(),
                MeshKind::Drum => b.drum(),
                MeshKind::Slab => b.cuboid(0.5 - SLAB_DEPTH / 2.0, 0.5 + SLAB_DEPTH / 2.0),
            }
            start..b.indices.len() as u32
        });
        Meshes {
            vertices: b.vertices,
            indices: b.indices,
            ranges,
        }
    }

    /// The index range of `kind`.
    pub(super) fn range(&self, kind: MeshKind) -> Range<u32> {
        self.ranges[kind.index()].clone()
    }

    /// The index range each shape is drawn with, by [`Shape::index`].
    pub(super) fn shape_ranges(&self) -> [Range<u32>; SHAPE_COUNT] {
        Shape::ALL.map(|s| self.range(MeshKind::of(s)))
    }
}

#[derive(Default)]
struct Builder {
    vertices: Vec<MeshVertex>,
    indices: Vec<u16>,
}

impl Builder {
    fn vertex(&mut self, position: [f32; 3], normal: [f32; 3], uv: [f32; 2], face: u32) -> u16 {
        let i = u16::try_from(self.vertices.len()).expect("meshes fit 16-bit indices");
        self.vertices.push(MeshVertex {
            position,
            normal,
            uv,
            face,
        });
        i
    }

    /// A flat polygon, corners counter-clockwise seen from outside, fanned
    /// from the first corner. `uv` and `face` per corner.
    fn polygon(&mut self, normal: [f32; 3], corners: &[([f32; 3], [f32; 2], u32)]) {
        let first = self.vertices.len();
        for &(p, uv, face) in corners {
            self.vertex(p, normal, uv, face);
        }
        let first = first as u16;
        for k in 1..corners.len() as u16 - 1 {
            self.indices
                .extend_from_slice(&[first, first + k, first + k + 1]);
        }
    }

    /// A wall quad from `a` to `b` along the ground, 0 to 1 high, seen from
    /// outside with `a` on the left. `top` is the face bits of its upper
    /// corners.
    fn wall(&mut self, normal: [f32; 3], a: [f32; 2], b: [f32; 2], top: u32) {
        self.polygon(
            normal,
            &[
                ([a[0], a[1], 0.0], [0.0, 0.0], 0),
                ([b[0], b[1], 0.0], [1.0, 0.0], 0),
                ([b[0], b[1], 1.0], [1.0, 1.0], top),
                ([a[0], a[1], 1.0], [0.0, 1.0], top),
            ],
        );
    }

    /// A box over x 0 to 1 and y `y0` to `y1`: top and four walls.
    fn cuboid(&mut self, y0: f32, y1: f32) {
        self.polygon(
            [0.0, 0.0, 1.0],
            &[
                ([0.0, y0, 1.0], [0.0, 0.0], FACE_TOP),
                ([1.0, y0, 1.0], [1.0, 0.0], FACE_TOP),
                ([1.0, y1, 1.0], [1.0, 1.0], FACE_TOP),
                ([0.0, y1, 1.0], [0.0, 1.0], FACE_TOP),
            ],
        );
        self.wall([0.0, -1.0, 0.0], [0.0, y0], [1.0, y0], 0);
        self.wall([1.0, 0.0, 0.0], [1.0, y0], [1.0, y1], 0);
        self.wall([0.0, 1.0, 0.0], [1.0, y1], [0.0, y1], 0);
        self.wall([-1.0, 0.0, 0.0], [0.0, y1], [0.0, y0], 0);
    }

    /// Walls up to the eaves, gable ends, and two roof slopes meeting at a
    /// ridge along y = 0.5. In the mesh every top corner is at z = 1; the
    /// shader lowers the [`FACE_EAVE`] ones by the roof rise.
    fn hall(&mut self) {
        let e = FACE_EAVE;
        let te = FACE_TOP | FACE_EAVE;
        self.wall([0.0, -1.0, 0.0], [0.0, 0.0], [1.0, 0.0], e);
        self.wall([0.0, 1.0, 0.0], [1.0, 1.0], [0.0, 1.0], e);
        // Gable ends: a wall with a triangle up to the ridge.
        self.polygon(
            [1.0, 0.0, 0.0],
            &[
                ([1.0, 0.0, 0.0], [0.0, 0.0], 0),
                ([1.0, 1.0, 0.0], [1.0, 0.0], 0),
                ([1.0, 1.0, 1.0], [1.0, 1.0], e),
                ([1.0, 0.5, 1.0], [0.5, 1.0], 0),
                ([1.0, 0.0, 1.0], [0.0, 1.0], e),
            ],
        );
        self.polygon(
            [-1.0, 0.0, 0.0],
            &[
                ([0.0, 1.0, 0.0], [0.0, 0.0], 0),
                ([0.0, 0.0, 0.0], [1.0, 0.0], 0),
                ([0.0, 0.0, 1.0], [1.0, 1.0], e),
                ([0.0, 0.5, 1.0], [0.5, 1.0], 0),
                ([0.0, 1.0, 1.0], [0.0, 1.0], e),
            ],
        );
        // Slopes. The normal is exact for the usual rise of half the
        // half-depth (see `HALL_ROOF_RISE` in the shader).
        let n = 1.0 / 5f32.sqrt();
        self.polygon(
            [0.0, -n, 2.0 * n],
            &[
                ([0.0, 0.0, 1.0], [0.0, 0.0], te),
                ([1.0, 0.0, 1.0], [1.0, 0.0], te),
                ([1.0, 0.5, 1.0], [1.0, 0.5], FACE_TOP),
                ([0.0, 0.5, 1.0], [0.0, 0.5], FACE_TOP),
            ],
        );
        self.polygon(
            [0.0, n, 2.0 * n],
            &[
                ([1.0, 1.0, 1.0], [1.0, 1.0], te),
                ([0.0, 1.0, 1.0], [0.0, 1.0], te),
                ([0.0, 0.5, 1.0], [0.0, 0.5], FACE_TOP),
                ([1.0, 0.5, 1.0], [1.0, 0.5], FACE_TOP),
            ],
        );
    }

    /// A prism of [`DRUM_SIDES`] sides inscribed in the unit square, with
    /// smooth side normals and a flat top.
    fn drum(&mut self) {
        let corner = |i: u32| {
            let a = std::f32::consts::TAU * i as f32 / DRUM_SIDES as f32;
            (a.cos(), a.sin())
        };
        // Sides: a strip with the seam vertex repeated so u runs 0 to 1.
        let base = self.vertices.len() as u16;
        for i in 0..=DRUM_SIDES {
            let (c, s) = corner(i % DRUM_SIDES);
            let (x, y) = (0.5 + 0.5 * c, 0.5 + 0.5 * s);
            let u = i as f32 / DRUM_SIDES as f32;
            self.vertex([x, y, 0.0], [c, s, 0.0], [u, 0.0], 0);
            self.vertex([x, y, 1.0], [c, s, 0.0], [u, 1.0], 0);
        }
        for i in 0..DRUM_SIDES as u16 {
            let (b0, t0, b1, t1) = (
                base + 2 * i,
                base + 2 * i + 1,
                base + 2 * i + 2,
                base + 2 * i + 3,
            );
            self.indices.extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
        }
        // Top: a fan around the centre.
        let up = [0.0, 0.0, 1.0];
        let centre = self.vertex([0.5, 0.5, 1.0], up, [0.5, 0.5], FACE_TOP);
        let ring = self.vertices.len() as u16;
        for i in 0..DRUM_SIDES {
            let (c, s) = corner(i);
            let (x, y) = (0.5 + 0.5 * c, 0.5 + 0.5 * s);
            self.vertex([x, y, 1.0], up, [x, y], FACE_TOP);
        }
        for i in 0..DRUM_SIDES as u16 {
            let next = (i + 1) % DRUM_SIDES as u16;
            self.indices
                .extend_from_slice(&[centre, ring + i, ring + next]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    /// Vertex position as the shader places it for a unit side and height
    /// with the usual hall roof rise of 0.25.
    fn placed(v: &MeshVertex) -> Vec3 {
        let mut p = Vec3::from(v.position);
        if v.face & FACE_EAVE != 0 {
            p.z -= 0.25;
        }
        p
    }

    fn triangles(m: &Meshes, kind: MeshKind) -> Vec<[MeshVertex; 3]> {
        m.indices[m.range(kind).start as usize..m.range(kind).end as usize]
            .chunks(3)
            .map(|t| {
                t.iter()
                    .map(|&i| m.vertices[i as usize])
                    .collect::<Vec<_>>()
            })
            .map(|t| [t[0], t[1], t[2]])
            .collect()
    }

    #[test]
    fn box_has_five_faces_and_no_bottom() {
        let m = Meshes::build();
        let tris = triangles(&m, MeshKind::Box);
        assert_eq!(tris.len(), 10);
        for kind in MeshKind::ALL {
            for t in triangles(&m, kind) {
                // Nothing faces down, and no triangle lies on the ground.
                assert!(t.iter().all(|v| v.normal[2] >= 0.0), "{kind:?}");
                assert!(t.iter().any(|v| v.position[2] > 0.0), "{kind:?}");
            }
        }
    }

    #[test]
    fn every_mesh_winds_outward() {
        let m = Meshes::build();
        for kind in MeshKind::ALL {
            for t in triangles(&m, kind) {
                let [a, b, c] = t.map(|v| placed(&v));
                let n = (b - a).cross(c - a);
                assert!(n.length() > 1e-6, "{kind:?}: degenerate triangle");
                let n = n.normalize();
                for v in &t {
                    let expected = Vec3::from(v.normal);
                    // Flat faces match exactly; drum sides are smooth.
                    assert!(n.dot(expected) > 0.95, "{kind:?}: {n} vs {expected}");
                    if kind != MeshKind::Drum || expected.z != 0.0 {
                        assert!(
                            (n - expected).length() < 1e-5,
                            "{kind:?}: {n} vs {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn meshes_stay_in_the_unit_cell() {
        let m = Meshes::build();
        for v in &m.vertices {
            for c in v.position {
                assert!((-1e-6..=1.0 + 1e-6).contains(&c), "{v:?}");
            }
            for c in v.uv {
                assert!((-1e-6..=1.0 + 1e-6).contains(&c), "{v:?}");
            }
        }
    }

    #[test]
    fn shapes_map_to_their_meshes() {
        let m = Meshes::build();
        let r = m.shape_ranges();
        let of = |s: Shape| r[s.index()].clone();
        assert_eq!(of(Shape::Tower), m.range(MeshKind::Box));
        assert_eq!(of(Shape::TestTower), m.range(MeshKind::Box));
        assert_eq!(of(Shape::Tile), m.range(MeshKind::Box));
        assert_eq!(of(Shape::Ghost), m.range(MeshKind::Box));
        assert_eq!(of(Shape::Hall), m.range(MeshKind::Hall));
        assert_eq!(of(Shape::Drum), m.range(MeshKind::Drum));
        assert_eq!(of(Shape::Slab), m.range(MeshKind::Slab));
        // Ranges are disjoint and cover the index array.
        let mut all: Vec<_> = MeshKind::ALL.iter().map(|&k| m.range(k)).collect();
        all.sort_by_key(|r| r.start);
        assert_eq!(all[0].start, 0);
        for w in all.windows(2) {
            assert_eq!(w[0].end, w[1].start);
        }
        assert_eq!(all[3].end as usize, m.indices.len());
    }

    #[test]
    fn drum_is_round_and_slab_is_a_plank() {
        let m = Meshes::build();
        let used = |kind: MeshKind| {
            let r = m.range(kind);
            m.indices[r.start as usize..r.end as usize]
                .iter()
                .map(|&i| m.vertices[i as usize])
                .collect::<Vec<_>>()
        };
        for v in used(MeshKind::Drum) {
            let d = glam::Vec2::new(v.position[0] - 0.5, v.position[1] - 0.5).length();
            assert!(d < 0.5 + 1e-6);
            assert!(d < 1e-6 || (d - 0.5).abs() < 1e-6);
        }
        for v in used(MeshKind::Slab) {
            assert!((0.2 - 1e-6..=0.8 + 1e-6).contains(&v.position[1]));
        }
    }

    #[test]
    fn hall_ridge_runs_east_west_at_full_height() {
        let m = Meshes::build();
        let r = m.range(MeshKind::Hall);
        let tops: Vec<_> = m.indices[r.start as usize..r.end as usize]
            .iter()
            .map(|&i| m.vertices[i as usize])
            .filter(|v| v.position[2] == 1.0)
            .collect();
        assert!(
            tops.iter()
                .filter(|v| v.face & FACE_EAVE == 0)
                .all(|v| v.position[1] == 0.5)
        );
        assert!(
            tops.iter()
                .filter(|v| v.face & FACE_EAVE != 0)
                .all(|v| v.position[1] == 0.0 || v.position[1] == 1.0)
        );
    }

    #[test]
    fn mesh_buffers_are_small() {
        let m = Meshes::build();
        // Box 20, hall 26, drum 51, slab 20 vertices: 4,212 bytes.
        assert_eq!(m.vertices.len(), 117);
        // Box 30, hall 42, drum 144, slab 30 indices: 492 bytes.
        assert_eq!(m.indices.len(), 246);
    }

    #[test]
    fn vertex_layout_matches_shader() {
        assert_eq!(size_of::<MeshVertex>(), 36);
        assert_eq!(std::mem::offset_of!(MeshVertex, uv), 24);
        assert_eq!(std::mem::offset_of!(MeshVertex, face), 32);
    }
}
