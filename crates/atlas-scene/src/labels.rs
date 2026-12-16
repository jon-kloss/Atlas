//! Labels (SDD 18.5 "Labels", 4.2, 17.3, 19): which labels a frame shows
//! for the zoom level in force, and where.
//!
//! Each frame [`Labeler::place`] gathers candidates from what is drawn,
//! orders them by priority, and places them greedily without overlap: at
//! most [`MAX_LABELS`], within a time budget ([`BUDGET_US`]). A label placed
//! last frame is tried first, at its previous slot, so nothing flickers.
//! Labels fade in and out over [`FADE_MS`] (0 under reduced motion).
//!
//! - **Candidates** come only from what is drawn. Systems: region and
//!   district plates. Modules: the module plates of the tiles in the cut.
//!   Files: the buildings of tiles drawn at building level, with a badge
//!   (17.3) beside a building with a parse problem or structure only.
//!   Symbols: the floors of the few buildings nearest the screen centre.
//!   Code: the signature and line number of each floor of the building
//!   nearest the centre. The ten landmarks (SDD 10) are labelled at every
//!   level, and a hub (SDD 6.3) carries a short "hub" mark at every level:
//!   both come from [`SceneData::spots`], so they show whatever the level
//!   draws, and they sort ahead of module and file names inside the same
//!   [`MAX_LABELS`].
//! - **Priority**: the selected, then the hovered node; then labels shown
//!   last frame; then by class, on-screen size (plates and buildings),
//!   distance to the screen centre, and the key. Floors have no size: the
//!   ones nearest the centre win. At most [`MAX_CANDIDATES`] are ordered and
//!   tried, so the cost does not grow with the city.
//! - **Placement**: each label is a screen rectangle at one of a few
//!   [`Slot`]s around its anchor, tested against the rectangles placed so
//!   far through a uniform grid of [`GRID_CELL_PX`] cells. Anchors behind
//!   the camera or off the screen are dropped before anything is measured.
//!   A landmark or hub that finds no free slot tries again once every
//!   candidate has had its turn, on a line of a column above, below and
//!   beside its anchor ([`LabelKind::stack_slots`], #604): the ten
//!   landmarks often sit in one district a few pixels apart.
//! - **Cross-fades** (#112): labels follow the incoming form. They read
//!   the target cut ([`Selection::cut`]), never the outgoing forms in
//!   [`Selection::fades`]; a label of the old form fades out at its slot
//!   while it is still a candidate, else it goes.
//! - **Persistence** is keyed by [`LabelKey`]: the node id the
//!   [`LabelSource`] gives, never an array index, which changes when the
//!   scene is updated.
//!
//! The scene holds no names: the caller's [`LabelSource`] gives text, ids
//! and floors, and its [`TextMeasure`] the glyph advances (the renderer's
//! fonts), so this crate does not depend on the renderer.
//!
//! What it reads of the scene: [`SceneData`]'s `district_order`,
//! `plate_of`, `region_plates`, `district_plates`, `module_plates`,
//! `nodes[..].chunk`, [`SceneData::module_block_modules`],
//! [`SceneData::buildings`] (chunk-local), [`SceneData::shape_span`],
//! [`SceneData::chunk_key`] and [`SceneData::anchor_origin`]; and
//! [`Selection::cut`].

use std::fmt::Write as _;

use crate::data::{BlockRecord, shape_height};
use crate::data::{DISTRICT_PLATE_Z, MODULE_PLATE_Z, PLOT_INSET, REGION_PLATE_Z, Rep, SceneData};
use crate::floors::{GAP, end_of, flags_of, split};
use crate::input::{BuildingFlags, Shape};
use crate::select::Selection;
use crate::view::View;
use crate::zoom::{LabelClass, ZoomLevel};

/// Most labels in one frame (SDD 19).
pub const MAX_LABELS: usize = 60;
/// Most candidates ordered and tried in one frame.
pub const MAX_CANDIDATES: usize = 512;
/// Placement budget per frame, microseconds (SDD 18.5).
pub const BUDGET_US: u64 = 500;
/// Fade in and fade out, ms. Not in the SDD (#111 assumption); 0 under
/// reduced motion.
pub const FADE_MS: f64 = 100.0;
/// Side of a collision grid cell, physical pixels.
pub const GRID_CELL_PX: f32 = 64.0;
/// Buildings whose floors are labelled at Symbols level.
pub const NEAREST_BUILDINGS: usize = 6;
/// The coarsest level that shows badges, and every finer one; `None` for
/// no badges. SDD 17.3 gives badges ("Affected buildings carry a badge",
/// "a \"structure only\" badge") but no level: Files and finer is a #111
/// assumption, switched here.
pub const BADGE_LEVELS: Option<ZoomLevel> = Some(ZoomLevel::Files);
/// Candidates always tried before the time budget can stop placement, so a
/// slow frame still has labels.
pub const MIN_TRIES: usize = 8;

/// What a label names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabelKind {
    /// A region plate (cities of more than 24 units).
    Region = 0,
    District = 1,
    Module = 2,
    File = 3,
    /// A parse problem or "structure only" marker beside a file (17.3).
    Badge = 4,
    /// A floor's symbol name.
    Symbol = 5,
    /// A floor's signature (Code level).
    Signature = 6,
    /// A floor's first line number (Code level).
    LineNumber = 7,
    /// A landmark's file name, at every zoom level (SDD 10).
    Landmark = 8,
    /// The short mark on a hub (SDD 6.3).
    Hub = 9,
}

impl LabelKind {
    pub const ALL: [LabelKind; 10] = [
        LabelKind::Region,
        LabelKind::District,
        LabelKind::Module,
        LabelKind::File,
        LabelKind::Badge,
        LabelKind::Symbol,
        LabelKind::Signature,
        LabelKind::LineNumber,
        LabelKind::Landmark,
        LabelKind::Hub,
    ];

    /// The class of the SDD 4.2 Labels column this kind belongs to. Region
    /// names count as district names. Signatures ([`LevelContent`]'s
    /// `signatures`) and badges (17.3) are not in that column.
    ///
    /// [`LevelContent`]: crate::LevelContent
    #[must_use]
    pub const fn class(self) -> Option<LabelClass> {
        match self {
            LabelKind::Region | LabelKind::District => Some(LabelClass::DistrictNames),
            LabelKind::Module => Some(LabelClass::ModuleNames),
            LabelKind::File => Some(LabelClass::FileNames),
            LabelKind::Symbol => Some(LabelClass::SymbolNames),
            LabelKind::LineNumber => Some(LabelClass::LineNumbers),
            LabelKind::Landmark => Some(LabelClass::Landmarks),
            LabelKind::Signature | LabelKind::Badge | LabelKind::Hub => None,
        }
    }

    /// Whether `level` shows this kind: its class is in the level's label
    /// classes; district and region names also at Modules (SDD 4.6:
    /// "Always visible at levels 1 and 2"); signatures where the level shows them; badges wherever
    /// buildings are individual (Files and finer, #111 assumption).
    #[must_use]
    pub const fn shown_at(self, level: ZoomLevel) -> bool {
        let content = level.content();
        match self {
            LabelKind::Signature => content.signatures,
            LabelKind::Region | LabelKind::District => level as u8 <= ZoomLevel::Modules as u8,
            // SDD 10 and 6.3: landmarks and hubs at every level, though the
            // level table of 4.2 lists landmarks at Systems only.
            LabelKind::Landmark | LabelKind::Hub => true,
            LabelKind::Badge => match BADGE_LEVELS {
                Some(from) => level as u8 >= from as u8,
                None => false,
            },
            _ => match self.class() {
                Some(c) => content.label_classes.contains(c),
                None => false,
            },
        }
    }

    #[must_use]
    pub const fn face(self) -> LabelFace {
        match self {
            LabelKind::Signature | LabelKind::LineNumber => LabelFace::Mono,
            _ => LabelFace::Sans,
        }
    }

    /// Text size before the display scale, pixels per em.
    #[must_use]
    pub const fn size_px(self) -> f32 {
        match self {
            LabelKind::Region => 22.0,
            LabelKind::District => 20.0,
            LabelKind::Module => 16.0,
            LabelKind::File => 14.0,
            LabelKind::Badge | LabelKind::LineNumber | LabelKind::Hub => 12.0,
            LabelKind::Landmark => 15.0,
            LabelKind::Symbol | LabelKind::Signature => 13.0,
        }
    }

    /// Fill colour, sRGB with straight alpha.
    #[must_use]
    pub const fn colour(self) -> [u8; 4] {
        match self {
            LabelKind::Region | LabelKind::District => [0xF2, 0xF4, 0xF8, 0xFF],
            LabelKind::Module | LabelKind::File | LabelKind::Symbol => [0xDC, 0xE1, 0xEA, 0xFF],
            LabelKind::Signature => [0xC8, 0xD2, 0xE0, 0xFF],
            LabelKind::LineNumber => [0x9A, 0xA3, 0xB2, 0xFF],
            LabelKind::Badge => [0xF0, 0xE4, 0x42, 0xFF],
            LabelKind::Landmark => [0xFF, 0xD1, 0x66, 0xFF],
            LabelKind::Hub => [0xFF, 0x9F, 0x6B, 0xFF],
        }
    }

    /// Slots tried for a new label, in order.
    #[must_use]
    pub const fn slots(self) -> &'static [Slot] {
        match self {
            LabelKind::Region | LabelKind::District | LabelKind::Module => {
                &[Slot::Centre, Slot::Above, Slot::Below]
            }
            LabelKind::File | LabelKind::Landmark => {
                &[Slot::Above, Slot::Right, Slot::Below, Slot::Left]
            }
            LabelKind::Hub => &[Slot::Right, Slot::Left, Slot::Above, Slot::Below],
            LabelKind::Badge | LabelKind::Symbol | LabelKind::Signature => {
                &[Slot::Right, Slot::Left, Slot::Above, Slot::Below]
            }
            LabelKind::LineNumber => &[Slot::Left, Slot::Right, Slot::Above, Slot::Below],
        }
    }

    /// Slots tried in a second round, once every candidate has tried its
    /// [`LabelKind::slots`], for a label that found none free. Landmarks
    /// keep their labels at every level (SDD 10) and hubs carry a mark
    /// (6.3), but they crowd: the ten landmarks often sit in one district a
    /// few pixels apart at Systems. So after the names have their places, a
    /// crowded landmark or hub takes a free line in a column above or below
    /// its anchor. Other kinds have none.
    #[must_use]
    pub const fn stack_slots(self) -> &'static [Slot] {
        match self {
            LabelKind::Landmark | LabelKind::Hub => &LANDMARK_STACK,
            _ => &[],
        }
    }

    /// Priority group: lower goes first, the index in [`LABEL_PRIORITY`].
    const fn group(self) -> u8 {
        let mut g = 0;
        while g < LABEL_PRIORITY.len() {
            let kinds = LABEL_PRIORITY[g];
            let mut i = 0;
            while i < kinds.len() {
                if kinds[i] as u8 == self as u8 {
                    return g as u8;
                }
                i += 1;
            }
            g += 1;
        }
        LABEL_PRIORITY.len() as u8
    }

    const fn is_floor(self) -> bool {
        matches!(
            self,
            LabelKind::Symbol | LabelKind::Signature | LabelKind::LineNumber
        )
    }
}

/// The order kinds are placed in when the screen cannot hold every label,
/// first group first (after the selected, hovered and already shown ones).
/// Landmarks first (SDD 10: they keep their labels at every level), then
/// region and district names (SDD 10: always visible at levels 1 and 2),
/// then hub marks (6.3), then module, file and floor names. A badge sorts
/// with its file. The SDD does not say whether landmarks or district names
/// win when both cannot fit: this order is the orchestrator's working
/// default (#604), asked of Jon as QUESTIONS 62; his answer changes only
/// this list.
pub const LABEL_PRIORITY: [&[LabelKind]; 7] = [
    &[LabelKind::Landmark],
    &[LabelKind::Region],
    &[LabelKind::District],
    &[LabelKind::Hub],
    &[LabelKind::Module],
    &[LabelKind::File, LabelKind::Badge],
    &[
        LabelKind::Symbol,
        LabelKind::Signature,
        LabelKind::LineNumber,
    ],
];

/// Lines a landmark's column reaches above and below its anchor.
const STACK_LINES: i8 = 8;

/// A landmark's second-round slots, nearest first: for each step out, the
/// centred line `k` up and down, then the lines `k - 1` up and down on
/// either side.
const LANDMARK_STACK: [Slot; 6 * (STACK_LINES as usize - 1)] = {
    let mut out = [Slot::Centre; 6 * (STACK_LINES as usize - 1)];
    let mut k = 2;
    let mut i = 0;
    while k <= STACK_LINES {
        out[i] = Slot::Stack(-k);
        out[i + 1] = Slot::Stack(k);
        out[i + 2] = Slot::StackLeft(-(k - 1));
        out[i + 3] = Slot::StackLeft(k - 1);
        out[i + 4] = Slot::StackRight(-(k - 1));
        out[i + 5] = Slot::StackRight(k - 1);
        k += 1;
        i += 6;
    }
    out
};

/// Which font a label is set in. The renderer maps it to its own faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LabelFace {
    Sans,
    Mono,
}

/// Where a label sits against its anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Centre,
    Above,
    Right,
    Below,
    Left,
    /// Centred on the anchor, `n` lines above it (`n` < 0) or below it
    /// (`n` > 0): `Stack(-1)` is where `Above` is and `Stack(1)` where
    /// `Below` is. Each line is the text's height plus the gap.
    Stack(i8),
    /// Ending left of the anchor, like `Left`, `n` lines up (`n` < 0) or
    /// down (`n` > 0); `StackLeft(0)` is `Left`.
    StackLeft(i8),
    /// Starting right of the anchor, like `Right`, `n` lines up or down;
    /// `StackRight(0)` is `Right`.
    StackRight(i8),
}

/// What a label is about, by array index: the index in the city's regions,
/// districts or modules, or the file index ([`crate::BuildingRecord::file`]),
/// and for floor labels the floor (band) index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LabelTarget {
    pub kind: LabelKind,
    pub index: u32,
    pub floor: u32,
}

/// What persists between frames: the kind, the node id the source gives
/// and the floor. Ordered so the key breaks priority ties.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LabelKey {
    pub kind: LabelKind,
    pub id: u64,
    pub floor: u32,
}

/// One floor of a building: its band as shares of the facade height from
/// the top (0 top, 1 bottom).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub top: f32,
    pub bottom: f32,
    /// Lines outside any symbol: drawn as a band, never labelled.
    pub gap: bool,
}

/// Text, ids and floors: what the scene does not hold.
pub trait LabelSource {
    /// A stable id for a region, district, module or file (`kind` is
    /// `Region`, `District`, `Module` or `File`) by its index: the node id
    /// when the city has one. Persistence is keyed by it.
    fn id(&self, kind: LabelKind, index: u32) -> u64;
    /// Writes the label's text into `out` (empty on entry). Left empty, the
    /// candidate is skipped. Not called for badges.
    fn text(&self, target: LabelTarget, out: &mut String);
    /// Appends the floors of file `file`, top first (empty on entry).
    fn floors(&self, file: u32, out: &mut Vec<Floor>);
}

/// Glyph metrics, from the renderer's fonts.
pub trait TextMeasure {
    /// Advance width of `text` set at `size_px` pixels per em.
    fn width(&self, face: LabelFace, text: &str, size_px: f32) -> f32;
    /// Ascender above and descender below the baseline, in ems (both
    /// positive).
    fn extent(&self, face: LabelFace) -> [f32; 2];
}

/// The floors of a strip of a [`crate::FloorTable`]'s words, for a
/// [`LabelSource`] built on one.
pub fn floors_from_strip(words: &[u32], strip: u32, out: &mut Vec<Floor>) {
    let (o, count) = split(strip);
    if strip == 0 || count == 0 {
        return;
    }
    let Some(words) = words.get(o..o + count) else {
        return;
    };
    let mut top = 0.0;
    for &w in words {
        let bottom = end_of(w) as f32 / 65535.0;
        out.push(Floor {
            top,
            bottom,
            gap: flags_of(w) & GAP != 0,
        });
        top = bottom;
    }
}

/// The selected and hovered nodes, as [`LabelSource::id`] gives them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Focus {
    pub selected: Option<u64>,
    pub hovered: Option<u64>,
}

/// When placement stops.
#[derive(Clone, Copy)]
pub enum Budget<'a> {
    /// After `limit_us` microseconds by the caller's monotonic clock,
    /// counted from the start of [`Labeler::place`]; at least
    /// [`MIN_TRIES`] candidates are tried first.
    Clock {
        now_us: &'a dyn Fn() -> u64,
        limit_us: u64,
    },
    /// After this many candidates were tried: deterministic, for tests.
    Steps(u32),
}

impl std::fmt::Debug for Budget<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Budget::Clock { limit_us, .. } => write!(f, "Clock({limit_us} us)"),
            Budget::Steps(n) => write!(f, "Steps({n})"),
        }
    }
}

/// Tuning. The defaults are the SDD's and the story's numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelParams {
    pub max_labels: usize,
    pub max_candidates: usize,
    pub fade_ms: f64,
    /// Physical pixels per logical pixel: text sizes and gaps scale by it.
    pub scale: f32,
    pub cell_px: f32,
    pub nearest_buildings: usize,
    /// Smallest on-screen side of a plate that gets a name, physical px.
    pub min_plate_px: f64,
    /// Smallest on-screen width of a building that gets a label, px.
    pub min_building_px: f64,
    /// Smallest on-screen height of a floor that gets a label, px.
    pub min_floor_px: f64,
    /// Space between the anchor and a label, and around each label, px
    /// before the scale.
    pub gap_px: f32,
}

impl Default for LabelParams {
    fn default() -> Self {
        LabelParams {
            max_labels: MAX_LABELS,
            max_candidates: MAX_CANDIDATES,
            fade_ms: FADE_MS,
            scale: 1.0,
            cell_px: GRID_CELL_PX,
            nearest_buildings: NEAREST_BUILDINGS,
            min_plate_px: 32.0,
            min_building_px: 6.0,
            min_floor_px: 6.0,
            gap_px: 3.0,
        }
    }
}

/// The floors the map draws for a building: its chunk's key (the chunk of
/// its [`crate::ArrayId`]), shape, index in the chunk's shape array, and the
/// floors appended to the vector.
pub type DrawnFloors<'a> = &'a dyn Fn(u32, Shape, u32, &mut Vec<Floor>);

/// One frame's inputs.
pub struct LabelFrame<'a> {
    pub scene: &'a SceneData,
    pub view: &'a View,
    /// The world view-projection matrix `view` was made from, column-major
    /// (`m[column][row]`), wgpu clip conventions.
    pub view_proj: [[f64; 4]; 4],
    pub selection: &'a Selection,
    pub level: ZoomLevel,
    /// Lens height of a building by chunk key, shape and chunk-local index,
    /// as [`crate::probe`] takes it.
    pub height: &'a dyn Fn(u32, Shape, u32) -> f32,
    pub focus: Focus,
    /// Monotonic time for fades, ms.
    pub now_ms: f64,
    /// Changes when the source's text may have changed (the scene
    /// version): cached text is fetched again.
    pub version: u64,
    /// The floors the map draws for a building ([`DrawnFloors`]: its floor
    /// strip, through [`floors_from_strip`]), so labels sit on the bands
    /// shown; `None` asks the [`LabelSource`] by file.
    pub floors: Option<DrawnFloors<'a>>,
}

/// A placed label: draw `text` with its baseline's left end at `origin`.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedLabel {
    pub key: LabelKey,
    pub text: String,
    pub face: LabelFace,
    /// Pixels per em, scale applied.
    pub size_px: f32,
    /// Left end of the baseline, physical pixels from the top-left.
    pub origin: [f32; 2],
    /// The text box: x0, y0, x1, y1, physical pixels.
    pub rect: [f32; 4],
    pub slot: Slot,
    /// 0 to 1; below 1 while fading.
    pub alpha: f32,
    pub colour: [u8; 4],
}

/// What one frame did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LabelStats {
    /// Candidates gathered.
    pub candidates: u32,
    /// Candidates tried.
    pub tried: u32,
    /// Labels placed at full priority (not fading out).
    pub placed: u32,
    /// Labels kept on screen while fading out.
    pub fading_out: u32,
    /// The budget stopped placement before the candidates ran out.
    pub cut_off: bool,
    /// Time from the start of `place` to the end, microseconds; 0 under a
    /// step budget.
    pub elapsed_us: u64,
    /// When the last running fade ends, ms; `None` when nothing fades.
    pub fading_until: Option<f64>,
}

/// The mark on a hub (SDD 6.3 gives a badge, not its look: #557 default, a
/// short text mark in the label layer).
/// Hubs marked in one frame, the nearest to the screen centre.
pub const MAX_HUB_LABELS: usize = 10;

pub const HUB_TEXT: &str = "hub";

const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Cand {
    key: LabelKey,
    target: LabelTarget,
    anchor: [f32; 2],
    size: f32,
    dist2: f32,
    tier: u8,
    /// Index in `kept`, or NONE.
    kept: u32,
    shown: bool,
}

#[derive(Clone, Debug)]
struct Kept {
    key: LabelKey,
    slot: Slot,
    /// Fading in (or in) when true, fading out when false.
    visible: bool,
    a0: f32,
    t0: f64,
    text: String,
    width: f32,
    size: f32,
    version: u64,
    /// This frame's candidate, or NONE.
    cand: u32,
    /// Output this frame.
    out: bool,
}

fn alpha(visible: bool, a0: f32, t0: f64, now: f64, fade: f64) -> f32 {
    if fade <= 0.0 {
        return if visible { 1.0 } else { 0.0 };
    }
    let d = ((now - t0) / fade).max(0.0) as f32;
    if visible {
        (a0 + d).min(1.0)
    } else {
        (a0 - d).max(0.0)
    }
}

/// Rectangles placed so far, bucketed by grid cell.
#[derive(Debug, Default)]
struct Grid {
    cols: usize,
    rows: usize,
    cell: f32,
    cells: Vec<Vec<u16>>,
    rects: Vec<[f32; 4]>,
}

impl Grid {
    fn reset(&mut self, size: [f32; 2], cell: f32) {
        let cell = cell.max(1.0);
        let cols = ((size[0] / cell).ceil() as usize).clamp(1, 4096);
        let rows = ((size[1] / cell).ceil() as usize).clamp(1, 4096);
        if cols * rows != self.cells.len() {
            self.cells = vec![Vec::new(); cols * rows];
        } else {
            self.cells.iter_mut().for_each(Vec::clear);
        }
        self.cols = cols;
        self.rows = rows;
        self.cell = cell;
        self.rects.clear();
    }

    fn range(&self, r: [f32; 4]) -> (usize, usize, usize, usize) {
        let c = |v: f32, n: usize| ((v / self.cell).floor().max(0.0) as usize).min(n - 1);
        (
            c(r[0], self.cols),
            c(r[2], self.cols),
            c(r[1], self.rows),
            c(r[3], self.rows),
        )
    }

    /// Whether `r` (already padded) overlaps any placed rectangle.
    fn hits(&self, r: [f32; 4]) -> bool {
        let (c0, c1, r0, r1) = self.range(r);
        for row in r0..=r1 {
            for col in c0..=c1 {
                for &i in &self.cells[row * self.cols + col] {
                    let o = self.rects[i as usize];
                    if r[0] < o[2] && o[0] < r[2] && r[1] < o[3] && o[1] < r[3] {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn insert(&mut self, r: [f32; 4]) {
        let i = self.rects.len() as u16;
        self.rects.push(r);
        let (c0, c1, r0, r1) = self.range(r);
        for row in r0..=r1 {
            for col in c0..=c1 {
                self.cells[row * self.cols + col].push(i);
            }
        }
    }
}

/// World to screen with the frame's matrix.
#[derive(Clone, Copy, Debug)]
struct Screen {
    rows: [[f64; 4]; 4],
    size: [f64; 2],
}

impl Screen {
    fn new(m: [[f64; 4]; 4], size: [f64; 2]) -> Screen {
        let row = |i: usize| [m[0][i], m[1][i], m[2][i], m[3][i]];
        Screen {
            rows: [row(0), row(1), row(2), row(3)],
            size,
        }
    }

    /// Pixel position of `p`, y down, or `None` behind the eye.
    fn project(&self, p: [f64; 3]) -> Option<[f64; 2]> {
        let dot = |r: [f64; 4]| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3];
        let w = dot(self.rows[3]);
        if w.is_nan() || w <= 1e-9 {
            return None;
        }
        let x = dot(self.rows[0]) / w;
        let y = dot(self.rows[1]) / w;
        let s = [
            (x + 1.0) * 0.5 * self.size[0],
            (1.0 - y) * 0.5 * self.size[1],
        ];
        (s[0].is_finite() && s[1].is_finite()).then_some(s)
    }

    /// Like [`Screen::project`], and on the screen.
    fn on_screen(&self, p: [f64; 3]) -> Option<[f64; 2]> {
        self.project(p)
            .filter(|s| s[0] >= 0.0 && s[1] >= 0.0 && s[0] <= self.size[0] && s[1] <= self.size[1])
    }
}

/// A building gathered at Files level or finer.
#[derive(Clone, Copy, Debug)]
struct Seen {
    file: u32,
    /// Chunk key.
    chunk: u32,
    shape: Shape,
    idx: u32,
    flags: u16,
    centre: [f64; 2],
    width: f64,
    height: f64,
    anchor: [f32; 2],
    size: f32,
    dist2: f32,
}

/// Chooses and places labels frame after frame; keeps what persists.
#[derive(Debug, Default)]
pub struct Labeler {
    params: LabelParams,
    kept: Vec<Kept>,
    out: Vec<PlacedLabel>,
    cands: Vec<Cand>,
    seen: Vec<Seen>,
    landmark_files: Vec<u32>,
    retry: Vec<u32>,
    slot_buf: Vec<Slot>,
    /// Screen boxes of the landmarks' and hubs' buildings this frame.
    marks: Vec<Mark>,
    plates: Vec<u32>,
    floors: Vec<Floor>,
    grid: Grid,
    text: String,
    added: Vec<Kept>,
    stats: LabelStats,
}

impl Labeler {
    #[must_use]
    pub fn new(params: LabelParams) -> Labeler {
        Labeler {
            params,
            ..Labeler::default()
        }
    }

    #[must_use]
    pub fn params(&self) -> &LabelParams {
        &self.params
    }

    pub fn set_params(&mut self, params: LabelParams) {
        self.params = params;
    }

    /// Forgets every kept label (a new scene).
    pub fn reset(&mut self) {
        self.kept.clear();
        self.out.clear();
    }

    /// The labels of the last frame placed.
    #[must_use]
    pub fn labels(&self) -> &[PlacedLabel] {
        &self.out
    }

    #[must_use]
    pub fn stats(&self) -> LabelStats {
        self.stats
    }

    /// Chooses and places this frame's labels.
    pub fn place(
        &mut self,
        frame: &LabelFrame<'_>,
        source: &dyn LabelSource,
        measure: &dyn TextMeasure,
        budget: Budget<'_>,
    ) -> &[PlacedLabel] {
        let start = match budget {
            Budget::Clock { now_us, .. } => now_us(),
            Budget::Steps(_) => 0,
        };
        let p = self.params;
        let size = frame.view.viewport;
        let screen = Screen::new(frame.view_proj, size);
        self.out.clear();
        self.cands.clear();
        self.stats = LabelStats::default();
        for k in &mut self.kept {
            k.cand = NONE;
            k.out = false;
        }

        self.gather(frame, source, &screen);
        self.stats.candidates = self.cands.len() as u32;

        // Persisted labels first: look each candidate up among the kept.
        for c in &mut self.cands {
            c.tier = if frame.focus.selected == Some(c.key.id) {
                2
            } else if frame.focus.hovered == Some(c.key.id) {
                1
            } else {
                0
            };
            if let Ok(i) = self.kept.binary_search_by(|k| k.key.cmp(&c.key)) {
                c.kept = i as u32;
                c.shown = self.kept[i].visible;
            }
        }
        let order = |a: &Cand, b: &Cand| {
            b.tier
                .cmp(&a.tier)
                .then(b.shown.cmp(&a.shown))
                .then(a.key.kind.group().cmp(&b.key.kind.group()))
                .then(b.size.total_cmp(&a.size))
                .then(a.dist2.total_cmp(&b.dist2))
                .then(a.key.cmp(&b.key))
        };
        if self.cands.len() > p.max_candidates && p.max_candidates > 0 {
            self.cands
                .select_nth_unstable_by(p.max_candidates - 1, order);
            self.cands.truncate(p.max_candidates);
        } else if p.max_candidates == 0 {
            self.cands.clear();
        }
        self.cands.sort_unstable_by(order);
        for (i, c) in self.cands.iter().enumerate() {
            if c.kept != NONE {
                self.kept[c.kept as usize].cand = i as u32;
            }
        }

        self.grid.reset([size[0] as f32, size[1] as f32], p.cell_px);
        self.added.clear();
        let fade = p.fade_ms.max(0.0);
        let now = frame.now_ms;
        let pad = p.gap_px * p.scale;
        let mut tried = 0usize;
        let mut ci = 0;
        // Candidates that found no slot and have stack slots, for the
        // second round, by index in `cands`.
        self.retry.clear();
        let mut ri = 0;
        while self.out.len() < p.max_labels {
            // The columns are tried once the groups up to the hubs have had
            // their turn, before module, file and floor names, so those can
            // never fill the 60 ahead of a crowded landmark (SDD 10).
            let retry_now = ri < self.retry.len()
                && self
                    .cands
                    .get(ci)
                    .is_none_or(|c| c.key.kind.group() > LabelKind::Hub.group());
            let (cand, second) = if !retry_now && ci < self.cands.len() {
                ci += 1;
                (ci - 1, false)
            } else if retry_now {
                ri += 1;
                (self.retry[ri - 1] as usize, true)
            } else {
                break;
            };
            let over = match budget {
                Budget::Clock { now_us, limit_us } => {
                    tried >= MIN_TRIES && now_us().saturating_sub(start) > limit_us
                }
                Budget::Steps(n) => tried >= n as usize,
            };
            if over {
                self.stats.cut_off = true;
                break;
            }
            tried += 1;
            let c = self.cands[cand];
            let kind = c.key.kind;
            let size_px = kind.size_px() * p.scale;
            // Text and width: cached for a kept label.
            let kept = (c.kept != NONE).then_some(c.kept as usize);
            let cached = kept.is_some_and(|i| {
                let k = &self.kept[i];
                k.version == frame.version && k.size == size_px
            });
            let prev_slot = kept.map(|i| self.kept[i].slot);
            self.text.clear();
            let width = if let (true, Some(i)) = (cached, kept) {
                self.text.push_str(&self.kept[i].text);
                self.kept[i].width
            } else {
                if kind == LabelKind::Badge {
                    badge_text(c.target.floor as u16, &mut self.text);
                } else if kind == LabelKind::Hub {
                    self.text.push_str(HUB_TEXT);
                } else if kind == LabelKind::Landmark {
                    // A landmark is named like its file.
                    let t = LabelTarget {
                        kind: LabelKind::File,
                        ..c.target
                    };
                    source.text(t, &mut self.text);
                } else {
                    source.text(c.target, &mut self.text);
                }
                if self.text.is_empty() {
                    continue;
                }
                measure.width(kind.face(), &self.text, size_px)
            };
            if !(width.is_finite() && width > 0.0) {
                continue;
            }
            let [asc, desc] = measure.extent(kind.face());
            let boxed = TextBox {
                width,
                ascent: asc * size_px,
                descent: desc * size_px,
                gap: pad,
            };
            // A landmark's or hub's label keeps off the other landmarks'
            // and hubs' buildings while any free slot does, so a label in a
            // column is never read as naming the building under it: the
            // first round and the columns keep off them; only then, as a
            // last resort, any free slot at all, nearest first.
            let marked = matches!(kind, LabelKind::Landmark | LabelKind::Hub);
            self.slot_buf.clear();
            // A kept label tries its slot first, in the round its slot
            // belongs to: one in a column is tried again only after the
            // slots beside its anchor, so it comes back when one frees.
            let prev_slot = prev_slot.filter(|p| second == kind.stack_slots().contains(p));
            if second {
                self.slot_buf.extend(prev_slot);
                self.slot_buf.extend(
                    kind.stack_slots()
                        .iter()
                        .copied()
                        .filter(|&s| Some(s) != prev_slot),
                );
            } else {
                self.slot_buf.extend(prev_slot);
                self.slot_buf.extend(
                    kind.slots()
                        .iter()
                        .copied()
                        .filter(|&s| Some(s) != prev_slot),
                );
            }
            let mut placed = None;
            for &slot in &self.slot_buf {
                let r = boxed.rect(c.anchor, slot);
                if inside(r, size)
                    && !self.grid.hits(padded(r, pad))
                    && !(marked && covers_other(&self.marks, r, c.anchor))
                {
                    placed = Some((slot, r));
                    break;
                }
            }
            if placed.is_none() && second {
                let all = kind.slots().iter().chain(kind.stack_slots());
                for &slot in all {
                    let r = boxed.rect(c.anchor, slot);
                    if inside(r, size) && !self.grid.hits(padded(r, pad)) {
                        placed = Some((slot, r));
                        break;
                    }
                }
            }
            let Some((slot, rect)) = placed else {
                if !second && !kind.stack_slots().is_empty() {
                    self.retry.push(cand as u32);
                }
                continue;
            };
            self.grid.insert(rect);
            let a = if c.kept != NONE {
                let k = &mut self.kept[c.kept as usize];
                let a_now = alpha(k.visible, k.a0, k.t0, now, fade);
                if !k.visible {
                    k.visible = true;
                    k.a0 = a_now;
                    k.t0 = now;
                }
                k.slot = slot;
                k.out = true;
                if !cached {
                    k.text.clone_from(&self.text);
                    k.width = width;
                    k.size = size_px;
                    k.version = frame.version;
                }
                alpha(true, k.a0, k.t0, now, fade)
            } else {
                self.added.push(Kept {
                    key: c.key,
                    slot,
                    visible: true,
                    a0: 0.0,
                    t0: now,
                    text: self.text.clone(),
                    width,
                    size: size_px,
                    version: frame.version,
                    cand: NONE,
                    out: true,
                });
                alpha(true, 0.0, now, now, fade)
            };
            self.out.push(PlacedLabel {
                key: c.key,
                text: self.text.clone(),
                face: kind.face(),
                size_px,
                origin: [rect[0], rect[1] + boxed.ascent],
                rect,
                slot,
                alpha: a,
                colour: kind.colour(),
            });
        }
        self.stats.tried = tried as u32;
        self.stats.placed = self.out.len() as u32;

        // Fading out: labels shown before and not placed now, still among
        // the candidates, at their slot if it is free.
        for k in &mut self.kept {
            if k.out {
                continue;
            }
            if k.visible {
                k.a0 = alpha(true, k.a0, k.t0, now, fade);
                k.t0 = now;
                k.visible = false;
            }
            let a = alpha(false, k.a0, k.t0, now, fade);
            if a <= 0.0 || k.cand == NONE || self.out.len() >= p.max_labels {
                continue;
            }
            let c = self.cands[k.cand as usize];
            let [asc, desc] = measure.extent(k.key.kind.face());
            let boxed = TextBox {
                width: k.width,
                ascent: asc * k.size,
                descent: desc * k.size,
                gap: pad,
            };
            let r = boxed.rect(c.anchor, k.slot);
            if k.width > 0.0 && inside(r, size) && !self.grid.hits(padded(r, pad)) {
                self.grid.insert(r);
                k.out = true;
                self.out.push(PlacedLabel {
                    key: k.key,
                    text: k.text.clone(),
                    face: k.key.kind.face(),
                    size_px: k.size,
                    origin: [r[0], r[1] + boxed.ascent],
                    rect: r,
                    slot: k.slot,
                    alpha: a,
                    colour: k.key.kind.colour(),
                });
                self.stats.fading_out += 1;
            }
        }
        // Keep what is on screen; forget the rest.
        self.kept.retain(|k| k.out);
        self.kept.append(&mut self.added);
        self.kept.sort_unstable_by_key(|a| a.key);
        self.stats.fading_until = self
            .kept
            .iter()
            .filter_map(|k| {
                let a = alpha(k.visible, k.a0, k.t0, now, fade);
                let target = if k.visible { 1.0 } else { 0.0 };
                (fade > 0.0 && a != target)
                    .then(|| k.t0 + fade * f64::from(if k.visible { 1.0 - k.a0 } else { k.a0 }))
            })
            .max_by(f64::total_cmp);
        if let Budget::Clock { now_us, .. } = budget {
            self.stats.elapsed_us = now_us().saturating_sub(start);
        }
        &self.out
    }

    /// Candidates for the level in force.
    fn gather(&mut self, frame: &LabelFrame<'_>, source: &dyn LabelSource, screen: &Screen) {
        let scene = frame.scene;
        let level = frame.level;
        let p = self.params;
        let centre = [screen.size[0] * 0.5, screen.size[1] * 0.5];
        let dist2 = |s: [f64; 2]| {
            let (dx, dy) = (s[0] - centre[0], s[1] - centre[1]);
            (dx * dx + dy * dy) as f32
        };
        let plate =
            |cands: &mut Vec<Cand>, kind: LabelKind, index: u32, b: &BlockRecord, z: f32| {
                let c = [
                    f64::from(b.local_xy[0]) + f64::from(b.size[0]) * 0.5,
                    f64::from(b.local_xy[1]) + f64::from(b.size[1]) * 0.5,
                    f64::from(z),
                ];
                let Some(s) = screen.on_screen(c) else {
                    return;
                };
                let side = f64::from(b.size[0].max(b.size[1]));
                let px = side * frame.view.px_per_cell(frame.view.distance_to(c));
                if px < p.min_plate_px {
                    return;
                }
                cands.push(Cand {
                    key: LabelKey {
                        kind,
                        id: source.id(kind, index),
                        floor: 0,
                    },
                    target: LabelTarget {
                        kind,
                        index,
                        floor: 0,
                    },
                    anchor: [s[0] as f32, s[1] as f32],
                    size: px as f32,
                    dist2: dist2(s),
                    tier: 0,
                    kept: NONE,
                    shown: false,
                });
            };
        if LabelKind::District.shown_at(level) {
            for (i, b) in scene.region_plates.iter().enumerate() {
                plate(
                    &mut self.cands,
                    LabelKind::Region,
                    i as u32,
                    b,
                    REGION_PLATE_Z,
                );
            }
            for (i, b) in scene.district_plates.iter().enumerate() {
                let index = scene.district_order.get(i).copied().unwrap_or(i as u32);
                plate(
                    &mut self.cands,
                    LabelKind::District,
                    index,
                    b,
                    DISTRICT_PLATE_Z,
                );
            }
        }
        if LabelKind::Module.shown_at(level) {
            self.plates.clear();
            for &(n, r) in &frame.selection.cut {
                if r >= Rep::Modules && (n as usize) < scene.nodes.len() {
                    // Module indices; their plates through `plate_of`.
                    self.plates.extend_from_slice(scene.module_block_modules(n));
                }
            }
            self.plates.sort_unstable();
            self.plates.dedup();
            for &m in &self.plates {
                let Some(b) = scene
                    .plate_of
                    .get(m as usize)
                    .and_then(|&pi| scene.module_plates.get(pi as usize))
                else {
                    continue;
                };
                plate(&mut self.cands, LabelKind::Module, m, b, MODULE_PLATE_Z);
            }
        }
        // Landmarks and hubs at every level, from where their plots are.
        self.landmark_files.clear();
        self.marks.clear();
        let mut hubs: Vec<Cand> = Vec::new();
        for s in scene.spots.iter() {
            let top = [s.centre[0], s.centre[1], f64::from(s.height)];
            let Some(sc) = screen.on_screen(top) else {
                continue;
            };
            let px = f64::from(s.footprint) * frame.view.px_per_cell(frame.view.distance_to(top));
            let id = source.id(LabelKind::File, s.file);
            let half = (px as f32 * 0.5).max(MARK_MIN_HALF_PX * p.scale);
            self.marks.push(Mark {
                anchor: [sc[0] as f32, sc[1] as f32],
                rect: [
                    sc[0] as f32 - half,
                    sc[1] as f32 - half,
                    sc[0] as f32 + half,
                    sc[1] as f32 + half,
                ],
            });
            for (flag, kind) in [
                (BuildingFlags::LANDMARK, LabelKind::Landmark),
                (BuildingFlags::HUB, LabelKind::Hub),
            ] {
                if s.flags & flag.0 == 0 {
                    continue;
                }
                let cand = Cand {
                    key: LabelKey { kind, id, floor: 0 },
                    target: LabelTarget {
                        kind,
                        index: s.file,
                        floor: 0,
                    },
                    anchor: [sc[0] as f32, sc[1] as f32],
                    size: px as f32,
                    dist2: dist2(sc),
                    tier: 0,
                    kept: NONE,
                    shown: false,
                };
                if kind == LabelKind::Landmark {
                    self.landmark_files.push(s.file);
                    self.cands.push(cand);
                } else {
                    hubs.push(cand);
                }
            }
        }
        // A city can have hundreds of hubs: the nearest few are marked, so
        // they cannot crowd the names out of the 60.
        if hubs.len() > MAX_HUB_LABELS {
            hubs.select_nth_unstable_by(MAX_HUB_LABELS - 1, |a, b| a.dist2.total_cmp(&b.dist2));
            hubs.truncate(MAX_HUB_LABELS);
        }
        self.cands.append(&mut hubs);
        if level < ZoomLevel::Files {
            return;
        }

        // Buildings of the tiles drawn at building level.
        self.seen.clear();
        for &(n, r) in &frame.selection.cut {
            if r != Rep::Buildings {
                continue;
            }
            let chunk = scene.nodes[n as usize].chunk;
            if chunk == crate::TOP_CHUNK {
                continue;
            }
            let key = scene.chunk_key(n);
            let o = scene.anchor_origin(n);
            for shape in Shape::ALL {
                if shape == Shape::Ghost {
                    continue;
                }
                let span = scene.shape_span(n, shape);
                let Some(recs) = scene.buildings(chunk, shape).get(span.range()) else {
                    continue;
                };
                for (k, rec) in recs.iter().enumerate() {
                    let idx = span.start + k as u32;
                    let half = f64::from(rec.footprint) * 0.5;
                    let c = [
                        o[0] + f64::from(rec.local_xy[0]) + half,
                        o[1] + f64::from(rec.local_xy[1]) + half,
                    ];
                    let h =
                        f64::from(shape_height(shape, (frame.height)(key, shape, idx)).max(0.0));
                    let top = [c[0], c[1], h];
                    let Some(s) = screen.on_screen(top) else {
                        continue;
                    };
                    let width = f64::from(rec.footprint) * (1.0 - 2.0 * f64::from(PLOT_INSET));
                    let px = width * frame.view.px_per_cell(frame.view.distance_to(top));
                    if px < p.min_building_px {
                        continue;
                    }
                    let Some(file) = scene.file_of(rec.id) else {
                        continue;
                    };
                    self.seen.push(Seen {
                        file,
                        chunk: key,
                        shape,
                        idx,
                        flags: rec.flags,
                        centre: c,
                        width,
                        height: h,
                        anchor: [s[0] as f32, s[1] as f32],
                        size: px as f32,
                        dist2: dist2(s),
                    });
                }
            }
        }
        let badge_mask = BuildingFlags::PARSE_PROBLEM.0 | BuildingFlags::STRUCTURE_ONLY.0;
        let push_badge = |cands: &mut Vec<Cand>, b: &Seen, id: u64| {
            if b.flags & badge_mask != 0 {
                cands.push(Cand {
                    key: LabelKey {
                        kind: LabelKind::Badge,
                        id,
                        floor: 0,
                    },
                    target: LabelTarget {
                        kind: LabelKind::Badge,
                        index: b.file,
                        floor: u32::from(b.flags),
                    },
                    anchor: b.anchor,
                    size: b.size,
                    dist2: b.dist2,
                    tier: 0,
                    kept: NONE,
                    shown: false,
                });
            }
        };
        if LabelKind::File.shown_at(level) {
            for b in &self.seen {
                let id = source.id(LabelKind::File, b.file);
                // A landmark already has its name above.
                if b.flags & BuildingFlags::LANDMARK.0 != 0 && self.landmark_files.contains(&b.file)
                {
                    push_badge(&mut self.cands, b, id);
                    continue;
                }
                self.cands.push(Cand {
                    key: LabelKey {
                        kind: LabelKind::File,
                        id,
                        floor: 0,
                    },
                    target: LabelTarget {
                        kind: LabelKind::File,
                        index: b.file,
                        floor: 0,
                    },
                    anchor: b.anchor,
                    size: b.size,
                    dist2: b.dist2,
                    tier: 0,
                    kept: NONE,
                    shown: false,
                });
                push_badge(&mut self.cands, b, id);
            }
            return;
        }

        // Symbols and Code: floors of the buildings nearest the centre.
        let nearest = if level == ZoomLevel::Code {
            1
        } else {
            p.nearest_buildings
        };
        let key = |b: &Seen| (b.dist2, b.file);
        if self.seen.len() > nearest && nearest > 0 {
            self.seen.select_nth_unstable_by(nearest - 1, |a, b| {
                key(a).0.total_cmp(&key(b).0).then(key(a).1.cmp(&key(b).1))
            });
        }
        self.seen.truncate(nearest);
        let kinds: &[LabelKind] = if level == ZoomLevel::Code {
            &[LabelKind::Signature, LabelKind::LineNumber]
        } else {
            &[LabelKind::Symbol]
        };
        let eye = frame.view.eye;
        for b in &self.seen {
            let id = source.id(LabelKind::File, b.file);
            push_badge(&mut self.cands, b, id);
            self.floors.clear();
            match frame.floors {
                Some(drawn) => drawn(b.chunk, b.shape, b.idx, &mut self.floors),
                None => source.floors(b.file, &mut self.floors),
            }
            // The facade that faces the eye.
            let (dx, dy) = (eye[0] - b.centre[0], eye[1] - b.centre[1]);
            let half = b.width * 0.5;
            let face = if dx.abs() >= dy.abs() {
                [b.centre[0] + half.copysign(dx), b.centre[1]]
            } else {
                [b.centre[0], b.centre[1] + half.copysign(dy)]
            };
            for (fi, f) in self.floors.iter().enumerate() {
                if f.gap {
                    continue;
                }
                let z = |share: f32| b.height * (1.0 - f64::from(share.clamp(0.0, 1.0)));
                let (Some(st), Some(sb)) = (
                    screen.project([face[0], face[1], z(f.top)]),
                    screen.project([face[0], face[1], z(f.bottom)]),
                ) else {
                    continue;
                };
                if (sb[1] - st[1]).abs().max((sb[0] - st[0]).abs()) < p.min_floor_px {
                    continue;
                }
                let mid = [face[0], face[1], z((f.top + f.bottom) * 0.5)];
                let Some(s) = screen.on_screen(mid) else {
                    continue;
                };
                for &kind in kinds {
                    self.cands.push(Cand {
                        key: LabelKey {
                            kind,
                            id,
                            floor: fi as u32,
                        },
                        target: LabelTarget {
                            kind,
                            index: b.file,
                            floor: fi as u32,
                        },
                        anchor: [s[0] as f32, s[1] as f32],
                        size: 0.0,
                        dist2: dist2(s),
                        tier: 0,
                        kept: NONE,
                        shown: false,
                    });
                }
            }
        }
        debug_assert!(
            self.cands
                .iter()
                .all(|c| !c.key.kind.is_floor() || c.size == 0.0)
        );
    }
}

/// Text of a badge for building flags.
fn badge_text(flags: u16, out: &mut String) {
    let f = BuildingFlags(flags);
    let parse = f.contains(BuildingFlags::PARSE_PROBLEM);
    let structure = f.contains(BuildingFlags::STRUCTURE_ONLY);
    match (parse, structure) {
        (true, true) => out.push_str("! structure only"),
        (true, false) => out.push('!'),
        (false, true) => out.push_str("structure only"),
        (false, false) => {}
    }
}

/// A label's text box around its anchor.
#[derive(Clone, Copy, Debug)]
struct TextBox {
    width: f32,
    ascent: f32,
    descent: f32,
    gap: f32,
}

impl TextBox {
    /// x0, y0, x1, y1 of the box at `slot` against `a`.
    fn rect(&self, a: [f32; 2], slot: Slot) -> [f32; 4] {
        let (w, h, g) = (self.width, self.ascent + self.descent, self.gap);
        let (x0, y0) = match slot {
            Slot::Centre => (a[0] - w * 0.5, a[1] - h * 0.5),
            Slot::Above => (a[0] - w * 0.5, a[1] - g - h),
            Slot::Below => (a[0] - w * 0.5, a[1] + g),
            Slot::Right => (a[0] + g, a[1] - h * 0.5),
            Slot::Left => (a[0] - g - w, a[1] - h * 0.5),
            Slot::Stack(n) => {
                let lines = f32::from(n.unsigned_abs().max(1) - 1) * (h + g);
                if n < 0 {
                    (a[0] - w * 0.5, a[1] - g - h - lines)
                } else {
                    (a[0] - w * 0.5, a[1] + g + lines)
                }
            }
            Slot::StackLeft(n) => (a[0] - g - w, a[1] - h * 0.5 + f32::from(n) * (h + g)),
            Slot::StackRight(n) => (a[0] + g, a[1] - h * 0.5 + f32::from(n) * (h + g)),
        };
        [x0, y0, x0 + w, y0 + h]
    }
}

/// Half the side of the smallest box kept clear around a landmark's or
/// hub's building, px before the scale: at Systems a building can be under
/// a pixel across.
const MARK_MIN_HALF_PX: f32 = 3.0;

/// A landmark's or hub's building on screen.
#[derive(Clone, Copy, Debug)]
struct Mark {
    anchor: [f32; 2],
    rect: [f32; 4],
}

/// Whether `r` covers a marked building other than the one at `own`.
fn covers_other(marks: &[Mark], r: [f32; 4], own: [f32; 2]) -> bool {
    marks.iter().any(|m| {
        let o = m.rect;
        m.anchor != own && r[0] < o[2] && o[0] < r[2] && r[1] < o[3] && o[1] < r[3]
    })
}

fn padded(r: [f32; 4], pad: f32) -> [f32; 4] {
    [r[0] - pad, r[1] - pad, r[2] + pad, r[3] + pad]
}

fn inside(r: [f32; 4], size: [f64; 2]) -> bool {
    r.iter().all(|v| v.is_finite())
        && r[0] >= 0.0
        && r[1] >= 0.0
        && f64::from(r[2]) <= size[0]
        && f64::from(r[3]) <= size[1]
}

/// Names for the synthetic city: made-up paths and symbols from the index,
/// the index as the id, and one to twelve equal floors per file. For tests,
/// the viewer and benchmarks.
#[derive(Clone, Copy, Debug, Default)]
pub struct SyntheticLabels;

const WORDS: [&str; 24] = [
    "core", "walk", "parse", "graph", "layout", "scene", "render", "index", "git", "api", "util",
    "net", "io", "store", "query", "cache", "event", "config", "auth", "model", "view", "text",
    "path", "task",
];

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn word(h: u64) -> &'static str {
    WORDS[(h % WORDS.len() as u64) as usize]
}

impl SyntheticLabels {
    fn floor_count(file: u32) -> u32 {
        1 + (mix(u64::from(file) ^ 0xF1) % 12) as u32
    }
}

impl LabelSource for SyntheticLabels {
    fn id(&self, _kind: LabelKind, index: u32) -> u64 {
        u64::from(index)
    }

    fn text(&self, t: LabelTarget, out: &mut String) {
        let h = mix(u64::from(t.index) ^ ((t.kind as u64) << 40));
        let (a, b) = (word(h), word(h >> 16));
        let _ = match t.kind {
            LabelKind::Region => write!(out, "{a}"),
            LabelKind::District => write!(out, "{a}-{b}"),
            LabelKind::Module => write!(out, "{a}/{b}"),
            LabelKind::File => write!(out, "{a}_{b}_{}.rs", t.index % 1000),
            LabelKind::Badge | LabelKind::Landmark | LabelKind::Hub => Ok(()),
            LabelKind::Symbol | LabelKind::Signature => {
                let s = mix(h ^ u64::from(t.floor));
                let name = format!("{}_{}", word(s), word(s >> 16));
                if t.kind == LabelKind::Symbol {
                    write!(out, "{name}")
                } else {
                    write!(out, "fn {name}(input: &{a}) -> Result<{b}>")
                }
            }
            LabelKind::LineNumber => write!(out, "{}", 1 + t.floor * 24),
        };
    }

    fn floors(&self, file: u32, out: &mut Vec<Floor>) {
        let n = Self::floor_count(file);
        for i in 0..n {
            out.push(Floor {
                top: i as f32 / n as f32,
                bottom: (i + 1) as f32 / n as f32,
                gap: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_detects_overlap_across_cells() {
        let mut g = Grid::default();
        g.reset([640.0, 480.0], 64.0);
        g.insert([10.0, 10.0, 200.0, 30.0]);
        assert!(g.hits([190.0, 25.0, 300.0, 40.0]));
        assert!(
            !g.hits([200.0, 10.0, 300.0, 30.0]),
            "touching is not overlap"
        );
        assert!(!g.hits([10.0, 40.0, 200.0, 60.0]));
        // Off the grid clamps to the edge cells.
        g.insert([600.0, 460.0, 700.0, 500.0]);
        assert!(g.hits([630.0, 470.0, 640.0, 480.0]));
        g.reset([640.0, 480.0], 64.0);
        assert!(!g.hits([10.0, 10.0, 200.0, 30.0]));
    }

    #[test]
    fn slots_sit_around_the_anchor() {
        let b = TextBox {
            width: 40.0,
            ascent: 8.0,
            descent: 2.0,
            gap: 3.0,
        };
        let a = [100.0, 100.0];
        assert_eq!(b.rect(a, Slot::Centre), [80.0, 95.0, 120.0, 105.0]);
        assert_eq!(b.rect(a, Slot::Above), [80.0, 87.0, 120.0, 97.0]);
        assert_eq!(b.rect(a, Slot::Below), [80.0, 103.0, 120.0, 113.0]);
        assert_eq!(b.rect(a, Slot::Right), [103.0, 95.0, 143.0, 105.0]);
        assert_eq!(b.rect(a, Slot::Left), [57.0, 95.0, 97.0, 105.0]);
        assert_eq!(b.rect(a, Slot::Stack(-1)), b.rect(a, Slot::Above));
        assert_eq!(b.rect(a, Slot::Stack(1)), b.rect(a, Slot::Below));
        assert_eq!(b.rect(a, Slot::Stack(-2)), [80.0, 74.0, 120.0, 84.0]);
        assert_eq!(b.rect(a, Slot::Stack(3)), [80.0, 129.0, 120.0, 139.0]);
        assert_eq!(b.rect(a, Slot::StackLeft(0)), b.rect(a, Slot::Left));
        assert_eq!(b.rect(a, Slot::StackRight(0)), b.rect(a, Slot::Right));
        assert_eq!(b.rect(a, Slot::StackLeft(-1)), [57.0, 82.0, 97.0, 92.0]);
        assert_eq!(b.rect(a, Slot::StackRight(2)), [103.0, 121.0, 143.0, 131.0]);
        assert!(inside(b.rect(a, Slot::Left), [200.0, 200.0]));
        assert!(!inside(b.rect([10.0, 10.0], Slot::Left), [200.0, 200.0]));
    }

    #[test]
    fn projection_drops_points_behind_the_eye() {
        // clip = (x, y, 0.1, -z + 10): the eye at z = 10 looking down.
        let m = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, 0.1, 10.0],
        ];
        let s = Screen::new(m, [100.0, 100.0]);
        assert_eq!(s.project([0.0, 0.0, 0.0]), Some([50.0, 50.0]));
        let p = s.project([5.0, 5.0, 0.0]).unwrap();
        assert!((p[0] - 75.0).abs() < 1e-9 && (p[1] - 25.0).abs() < 1e-9);
        assert_eq!(s.project([0.0, 0.0, 20.0]), None);
        assert_eq!(s.on_screen([30.0, 0.0, 0.0]), None);
    }

    #[test]
    fn alpha_fades_both_ways() {
        assert_eq!(alpha(true, 0.0, 0.0, 50.0, 100.0), 0.5);
        assert_eq!(alpha(true, 0.0, 0.0, 150.0, 100.0), 1.0);
        assert_eq!(alpha(false, 1.0, 0.0, 25.0, 100.0), 0.75);
        assert_eq!(alpha(false, 0.5, 0.0, 100.0, 100.0), 0.0);
        assert_eq!(alpha(true, 0.0, 0.0, 0.0, 0.0), 1.0);
        assert_eq!(alpha(false, 1.0, 0.0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn kinds_follow_the_level_table() {
        use LabelKind as K;
        use ZoomLevel as Z;
        let shown = |z: Z| -> Vec<K> { K::ALL.into_iter().filter(|k| k.shown_at(z)).collect() };
        // Landmarks and hubs show at every level (SDD 10, 6.3).
        let (l, h) = (K::Landmark, K::Hub);
        assert_eq!(shown(Z::Systems), [K::Region, K::District, l, h]);
        assert_eq!(shown(Z::Modules), [K::Region, K::District, K::Module, l, h]);
        assert_eq!(shown(Z::Files), [K::File, K::Badge, l, h]);
        assert_eq!(shown(Z::Symbols), [K::Badge, K::Symbol, l, h]);
        assert_eq!(
            shown(Z::Code),
            [K::Badge, K::Signature, K::LineNumber, l, h]
        );
    }

    #[test]
    fn floors_come_from_a_strip() {
        let mut t = crate::FloorTable::new();
        let sym = |n, a, b| crate::SymbolIn {
            node: atlas_core::NodeId(n),
            start_line: a,
            end_line: b,
            parent_class: None,
        };
        // Lines 41 to 49 are outside any symbol: a gap band.
        let strip = t.insert(3, &[sym(7, 1, 40), sym(8, 50, 100)], 100).unwrap();
        let mut out = Vec::new();
        floors_from_strip(t.words(), strip, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].top, 0.0);
        assert!((out[0].bottom - 0.4).abs() < 0.01);
        assert_eq!(
            out.iter().map(|f| f.gap).collect::<Vec<_>>(),
            [false, true, false]
        );
        assert_eq!(out[1].top, out[0].bottom);
        assert_eq!(out[2].bottom, 1.0);
        out.clear();
        floors_from_strip(t.words(), 0, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn badge_texts() {
        let mut s = String::new();
        badge_text(BuildingFlags::PARSE_PROBLEM.0, &mut s);
        assert_eq!(s, "!");
        s.clear();
        badge_text(BuildingFlags::STRUCTURE_ONLY.0, &mut s);
        assert_eq!(s, "structure only");
        s.clear();
        badge_text(BuildingFlags::UPDATING.0, &mut s);
        assert!(s.is_empty());
    }
}
