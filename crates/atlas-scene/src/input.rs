//! What the scene is built from: the laid-out city plus, per file, its
//! shape, badges and unit (SDD 4.1, 17.3, 21).
//!
//! [`SceneInput`] borrows everything; filling it from the graph is #103.
//! [`synthetic_input`] gives a synthetic city a fixed kind mix for tests,
//! benchmarks and the viewer.

use atlas_core::{FileKind, NodeId};
use atlas_layout::City;

/// Building shape by kind of file (SDD 4.1 "Building shapes by kind").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Shape {
    /// Source code.
    Tower = 0,
    /// Tests: a tower with a hatched roof.
    TestTower = 1,
    /// Data definitions: schemas, models, migrations. Low and wide.
    Hall = 2,
    /// Configuration and manifests. Flat, half a unit tall.
    Tile = 3,
    /// Assets. A cylinder.
    Drum = 4,
    /// Documentation. Flat, half a unit tall.
    Slab = 5,
    /// Generated or vendored. A wireframe, collapsed by default.
    Ghost = 6,
}

/// Number of shapes, and of building arrays in [`crate::SceneData`].
pub const SHAPE_COUNT: usize = 7;

impl Shape {
    /// Every shape, in array order.
    pub const ALL: [Shape; SHAPE_COUNT] = [
        Shape::Tower,
        Shape::TestTower,
        Shape::Hall,
        Shape::Tile,
        Shape::Drum,
        Shape::Slab,
        Shape::Ghost,
    ];

    /// The shape of a kind of file. One to one, except that vendored files
    /// are ghosts too (SDD 4.1).
    #[must_use]
    pub const fn of(kind: FileKind) -> Shape {
        match kind {
            FileKind::Source => Shape::Tower,
            FileKind::Test => Shape::TestTower,
            FileKind::Data => Shape::Hall,
            FileKind::Config => Shape::Tile,
            FileKind::Asset => Shape::Drum,
            FileKind::Doc => Shape::Slab,
            FileKind::Generated | FileKind::Vendored => Shape::Ghost,
        }
    }

    /// The shape stored as `n`, if any.
    #[must_use]
    pub const fn from_u8(n: u8) -> Option<Shape> {
        if (n as usize) < SHAPE_COUNT {
            Some(Shape::ALL[n as usize])
        } else {
            None
        }
    }

    /// Index of this shape's building array.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Per-building badges and states (SDD 17.3, 21). A plain bit set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BuildingFlags(pub u16);

impl BuildingFlags {
    pub const EMPTY: BuildingFlags = BuildingFlags(0);
    /// Syntax errors: what parsed is shown, with a badge.
    pub const PARSE_PROBLEM: BuildingFlags = BuildingFlags(1 << 0);
    /// No grammar for the language: file level only.
    pub const STRUCTURE_ONLY: BuildingFlags = BuildingFlags(1 << 1);
    /// Over 50,000 lines: footprint capped at the largest bucket.
    pub const VERY_LARGE: BuildingFlags = BuildingFlags(1 << 2);
    /// Changed since the last index: a thin pulse.
    pub const UPDATING: BuildingFlags = BuildingFlags(1 << 3);
    /// More than 5% of non-test files depend on it (SDD 6.3): a hub badge,
    /// and its edges stay out of the default bundles.
    pub const HUB: BuildingFlags = BuildingFlags(1 << 4);
    /// One of the ten highest-reach files (SDD 10): its label stays at
    /// every zoom level.
    pub const LANDMARK: BuildingFlags = BuildingFlags(1 << 5);

    #[must_use]
    pub const fn contains(self, other: BuildingFlags) -> bool {
        self.0 & other.0 == other.0
    }

    #[must_use]
    pub const fn union(self, other: BuildingFlags) -> BuildingFlags {
        BuildingFlags(self.0 | other.0)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for BuildingFlags {
    type Output = BuildingFlags;
    fn bitor(self, rhs: BuildingFlags) -> BuildingFlags {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for BuildingFlags {
    fn bitor_assign(&mut self, rhs: BuildingFlags) {
        *self = self.union(rhs);
    }
}

/// One file of the scene, parallel to [`City::buildings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileIn {
    /// The file's node ([`NodeId`] 0 for a synthetic city).
    pub node: NodeId,
    pub shape: Shape,
    pub flags: BuildingFlags,
    /// Index of the file's unit (district), which names its colour.
    pub unit: u32,
}

/// Everything the scene is built from.
#[derive(Clone, Copy, Debug)]
pub struct SceneInput<'a> {
    pub city: &'a City,
    /// One entry per [`City::buildings`], in the same order.
    pub files: &'a [FileIn],
    /// Number of units; every `FileIn::unit` is below it.
    pub unit_count: u32,
}

impl<'a> SceneInput<'a> {
    /// Pairs a city with its files. Panics if the lengths differ, a unit
    /// is out of range (caller bugs), or the city has more files, modules,
    /// districts or regions than a pick word can name (2^28 of each,
    /// [`crate::pick::check_count`]).
    #[must_use]
    pub fn new(city: &'a City, files: &'a [FileIn], unit_count: u32) -> SceneInput<'a> {
        assert_eq!(city.buildings.len(), files.len(), "one FileIn per building");
        assert!(
            files.iter().all(|f| f.unit < unit_count),
            "unit index out of range"
        );
        use crate::pick::{PickKind, check_count};
        for (kind, count) in [
            (PickKind::File, files.len()),
            (PickKind::Module, city.modules.len()),
            (PickKind::District, city.districts.len()),
            (PickKind::Region, city.regions.len()),
        ] {
            if let Err(e) = check_count(kind, count) {
                panic!("{e}");
            }
        }
        SceneInput {
            city,
            files,
            unit_count,
        }
    }
}

/// Kind mix of [`synthetic_input`], percent: source, tests, configuration,
/// documentation, assets, data definitions, generated.
pub const SYNTHETIC_MIX: [(FileKind, u32); 7] = [
    (FileKind::Source, 70),
    (FileKind::Test, 12),
    (FileKind::Config, 6),
    (FileKind::Doc, 5),
    (FileKind::Asset, 4),
    (FileKind::Data, 2),
    (FileKind::Generated, 1),
];

/// One in this many synthetic files carries each badge.
const SYNTHETIC_BADGE_ONE_IN: u64 = 500;

/// Files for a synthetic city: the [`SYNTHETIC_MIX`] of kinds drawn with
/// an integer generator, the unit is the file's district, and a few files
/// carry badges. The same city and seed always give the same files.
#[must_use]
pub fn synthetic_input(city: &City, seed: u64) -> Vec<FileIn> {
    let mut state = seed;
    let mut next = || {
        // SplitMix64: a fixed algorithm, the same stream everywhere.
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    city.buildings
        .iter()
        .map(|b| {
            let mut r = next() % 100;
            let mut kind = FileKind::Source;
            for &(k, pct) in &SYNTHETIC_MIX {
                if r < u64::from(pct) {
                    kind = k;
                    break;
                }
                r -= u64::from(pct);
            }
            let badge = next();
            let mut flags = BuildingFlags::EMPTY;
            if badge.is_multiple_of(SYNTHETIC_BADGE_ONE_IN) {
                flags |= BuildingFlags::PARSE_PROBLEM;
            }
            if (badge / SYNTHETIC_BADGE_ONE_IN).is_multiple_of(SYNTHETIC_BADGE_ONE_IN) {
                flags |= BuildingFlags::STRUCTURE_ONLY;
            }
            if usize::from(b.bucket) == atlas_layout::grid::BUCKET_COUNT - 1
                && (badge >> 40).is_multiple_of(8)
            {
                flags |= BuildingFlags::VERY_LARGE;
            }
            let unit = city.modules.get(b.module as usize).map_or(0, |m| m.parent);
            FileIn {
                node: NodeId(0),
                shape: Shape::of(kind),
                flags,
                unit,
            }
        })
        .collect()
}

/// Number of units of a synthetic city: its districts (at least one).
#[must_use]
pub fn synthetic_unit_count(city: &City) -> u32 {
    (city.districts.len() as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_mapping_table() {
        let table = [
            (FileKind::Source, Shape::Tower, 0),
            (FileKind::Test, Shape::TestTower, 1),
            (FileKind::Data, Shape::Hall, 2),
            (FileKind::Config, Shape::Tile, 3),
            (FileKind::Asset, Shape::Drum, 4),
            (FileKind::Doc, Shape::Slab, 5),
            (FileKind::Generated, Shape::Ghost, 6),
            (FileKind::Vendored, Shape::Ghost, 6),
        ];
        for (kind, shape, n) in table {
            assert_eq!(Shape::of(kind), shape, "{kind:?}");
            assert_eq!(shape as u8, n);
            assert_eq!(Shape::from_u8(n), Some(shape));
            assert_eq!(Shape::ALL[shape.index()], shape);
        }
        assert_eq!(Shape::from_u8(7), None);
    }

    #[test]
    fn flags_are_distinct_bits() {
        let all = [
            BuildingFlags::PARSE_PROBLEM,
            BuildingFlags::STRUCTURE_ONLY,
            BuildingFlags::VERY_LARGE,
            BuildingFlags::UPDATING,
            BuildingFlags::HUB,
            BuildingFlags::LANDMARK,
        ];
        let mut acc = BuildingFlags::EMPTY;
        for f in all {
            assert_eq!(f.0.count_ones(), 1);
            assert!(!acc.contains(f));
            acc |= f;
            assert!(acc.contains(f));
        }
        assert!(!acc.is_empty() && BuildingFlags::EMPTY.is_empty());
    }

    #[test]
    fn synthetic_mix_is_close_to_the_table() {
        let city = atlas_layout::generate(&atlas_layout::SyntheticParams {
            buildings: 100_000,
            seed: 3,
            ..atlas_layout::SyntheticParams::default()
        });
        let files = synthetic_input(&city, 9);
        assert_eq!(files, synthetic_input(&city, 9));
        assert_ne!(files, synthetic_input(&city, 10));
        let mut counts = [0usize; SHAPE_COUNT];
        for f in &files {
            counts[f.shape.index()] += 1;
        }
        for &(kind, pct) in &SYNTHETIC_MIX {
            let got = counts[Shape::of(kind).index()] as f64 / files.len() as f64 * 100.0;
            assert!((got - f64::from(pct)).abs() < 0.5, "{kind:?}: {got:.2}%");
        }
        for (f, b) in files.iter().zip(&city.buildings) {
            assert_eq!(f.unit, city.modules[b.module as usize].parent);
        }
        let input = SceneInput::new(&city, &files, synthetic_unit_count(&city));
        assert_eq!(input.files.len(), city.buildings.len());
    }
}
