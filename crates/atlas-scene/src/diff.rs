//! Scene changes as small messages (SDD 18.6): what the scene worker sends
//! and what the frame loop applies at the start of a frame without waiting.
//!
//! A [`DiffBatch`] is tagged with the version it produces. The consumer
//! applies a whole batch or none of it, so instance buffers and the spans of
//! the [`SceneSnapshot`] that selection reads always agree. [`SceneModel`] is
//! the reference consumer: a CPU copy of every array, used by the tests to
//! check that replaying the diffs gives exactly the arrays of a direct build,
//! and by #106 as the model of what a GPU buffer holds.
//!
//! The channel ([`diff_channel`]) is `std::sync::mpsc`, which builds for
//! `wasm32-unknown-unknown`; the receiving side only has
//! [`DiffReceiver::try_recv`], which never blocks.

use std::sync::Arc;
use std::sync::mpsc;

use crate::data::SceneData;
use crate::input::{SHAPE_COUNT, Shape};
use crate::record::{BLOCK_RECORD_BYTES, BUILDING_RECORD_BYTES, LENS_ENTRY_BYTES, block, building};

/// Number of arrays a scene has: [`ArrayId::ALL`].
pub const ARRAY_COUNT: usize = SHAPE_COUNT + 6;

/// One instance array of the scene. Building arrays hold building records
/// ([`crate::record::BUILDING_RECORD_BYTES`] each), the others block records
/// ([`crate::record::BLOCK_RECORD_BYTES`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArrayId {
    /// [`SceneData::buildings`] of one shape.
    Buildings(Shape),
    /// [`SceneData::module_blocks`].
    ModuleBlocks,
    /// [`SceneData::district_blocks`].
    DistrictBlocks,
    /// [`SceneData::district_plates`].
    DistrictPlates,
    /// [`SceneData::module_plates`].
    ModulePlates,
    /// [`SceneData::region_blocks`].
    RegionBlocks,
    /// [`SceneData::region_plates`].
    RegionPlates,
}

impl ArrayId {
    /// Every array, in [`ArrayId::index`] order.
    pub const ALL: [ArrayId; ARRAY_COUNT] = [
        ArrayId::Buildings(Shape::Tower),
        ArrayId::Buildings(Shape::TestTower),
        ArrayId::Buildings(Shape::Hall),
        ArrayId::Buildings(Shape::Tile),
        ArrayId::Buildings(Shape::Drum),
        ArrayId::Buildings(Shape::Slab),
        ArrayId::Buildings(Shape::Ghost),
        ArrayId::ModuleBlocks,
        ArrayId::DistrictBlocks,
        ArrayId::DistrictPlates,
        ArrayId::ModulePlates,
        ArrayId::RegionBlocks,
        ArrayId::RegionPlates,
    ];

    /// Position in [`ArrayId::ALL`].
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            ArrayId::Buildings(s) => s as usize,
            ArrayId::ModuleBlocks => SHAPE_COUNT,
            ArrayId::DistrictBlocks => SHAPE_COUNT + 1,
            ArrayId::DistrictPlates => SHAPE_COUNT + 2,
            ArrayId::ModulePlates => SHAPE_COUNT + 3,
            ArrayId::RegionBlocks => SHAPE_COUNT + 4,
            ArrayId::RegionPlates => SHAPE_COUNT + 5,
        }
    }

    /// Bytes per record.
    #[must_use]
    pub const fn record_bytes(self) -> usize {
        match self {
            ArrayId::Buildings(_) => BUILDING_RECORD_BYTES,
            _ => BLOCK_RECORD_BYTES,
        }
    }

    /// Whether the array is a plate array: plates have no lens values.
    #[must_use]
    pub const fn is_plate(self) -> bool {
        matches!(
            self,
            ArrayId::DistrictPlates | ArrayId::ModulePlates | ArrayId::RegionPlates
        )
    }

    /// Byte offsets of the height and colour of `slot` in a record.
    #[must_use]
    pub const fn slot_offsets(self, slot: Slot) -> (usize, usize) {
        match (self, slot) {
            (ArrayId::Buildings(_), Slot::A) => (building::HEIGHT_A, building::COLOR_A),
            (ArrayId::Buildings(_), Slot::B) => (building::HEIGHT_B, building::COLOR_B),
            (_, Slot::A) => (block::HEIGHT_A, block::COLOR_A),
            (_, Slot::B) => (block::HEIGHT_B, block::COLOR_B),
        }
    }
}

impl From<crate::select::BatchKind> for ArrayId {
    /// The array a batch of this kind draws from.
    fn from(kind: crate::select::BatchKind) -> ArrayId {
        use crate::select::BatchKind;
        match kind {
            BatchKind::Buildings(shape) => ArrayId::Buildings(shape),
            BatchKind::ModuleBlocks => ArrayId::ModuleBlocks,
            BatchKind::DistrictBlocks => ArrayId::DistrictBlocks,
            BatchKind::RegionBlocks => ArrayId::RegionBlocks,
            BatchKind::DistrictPlates => ArrayId::DistrictPlates,
            BatchKind::ModulePlates => ArrayId::ModulePlates,
            BatchKind::RegionPlates => ArrayId::RegionPlates,
        }
    }
}

/// One of the two lens slots every instance carries (SDD 18.5). The
/// renderer's blend factor is 0.0 at `A` and 1.0 at `B`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    #[must_use]
    pub const fn other(self) -> Slot {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }
}

/// How far a build has got (SDD 18.2, 17.3). Each stage is drawable by
/// itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SceneStage {
    /// District and module plates only; every building and block array is
    /// empty and the snapshot's spans are empty.
    Ground,
    /// Every plot as a flat footprint, [`crate::FLAT_HEIGHT`] tall, in its
    /// unit's colour; blocks flat too.
    Plots,
    /// Buildings at footprint size and lens height 1 (tiles, slabs and
    /// ghosts at their own flat heights), in their unit's colour.
    Buildings,
    /// Heights and colours from the measured values or the lens.
    Measured,
}

/// What selection reads: immutable scene data shared by `Arc`, and the
/// version it belongs to.
#[derive(Clone, Debug)]
pub struct SceneSnapshot {
    pub version: u64,
    pub data: Arc<SceneData>,
}

/// One change to the scene.
#[derive(Clone, Debug)]
pub enum SceneDiff {
    /// The array's whole contents: `len` records.
    Replace {
        array: ArrayId,
        bytes: Arc<[u8]>,
        len: u32,
    },
    /// Whole records from record `offset` on.
    Write {
        array: ArrayId,
        offset: u32,
        bytes: Arc<[u8]>,
    },
    /// Height and colour of `slot` for every record of `array`, one
    /// [`crate::record::LENS_ENTRY_BYTES`] entry per record (height `f32`,
    /// colour `u32`, little-endian), written into the slot's fields.
    LensSet {
        slot: Slot,
        array: ArrayId,
        bytes: Arc<[u8]>,
    },
    /// Blend toward `slot`: the renderer animates its blend factor to it.
    Show { slot: Slot },
    /// Words of the floor table from word `offset` on (#99, #107).
    Floors { offset: u32, words: Arc<[u32]> },
    /// The scene data selection reads from now on.
    Snapshot(SceneSnapshot),
    /// The stage the scene has reached.
    Stage(SceneStage),
}

/// Diffs to apply together, producing scene version `version`. Versions
/// rise by one per batch.
#[derive(Clone, Debug)]
pub struct DiffBatch {
    pub version: u64,
    pub diffs: Vec<SceneDiff>,
}

/// Why a batch was refused. A refused batch changes nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The batch's version is not above the model's: a stale result.
    Stale { have: u64, got: u64 },
    /// A `Replace` whose byte length is not `len` records.
    BadReplace { array: ArrayId },
    /// A `Write` that is not whole records or reaches past the array.
    BadWrite { array: ArrayId },
    /// A `LensSet` that is not one entry per record, or names a plate array.
    BadLensSet { array: ArrayId },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::Stale { have, got } => {
                write!(f, "batch version {got} is not above {have}")
            }
            ApplyError::BadReplace { array } => write!(f, "bad replace of {array:?}"),
            ApplyError::BadWrite { array } => write!(f, "bad write to {array:?}"),
            ApplyError::BadLensSet { array } => write!(f, "bad lens set for {array:?}"),
        }
    }
}

impl std::error::Error for ApplyError {}

/// A CPU copy of everything the diffs describe: the reference consumer.
#[derive(Clone, Debug, Default)]
pub struct SceneModel {
    /// Version of the last batch applied; 0 before any.
    pub version: u64,
    /// Bytes of every array, by [`ArrayId::index`].
    pub arrays: [Vec<u8>; ARRAY_COUNT],
    /// The floor table.
    pub floors: Vec<u32>,
    /// The slot the last [`SceneDiff::Show`] named.
    pub shown: Option<Slot>,
    pub stage: Option<SceneStage>,
    pub snapshot: Option<SceneSnapshot>,
}

impl SceneModel {
    /// Records in `array`.
    #[must_use]
    pub fn len(&self, array: ArrayId) -> usize {
        self.arrays[array.index()].len() / array.record_bytes()
    }

    /// Bytes of `array`.
    #[must_use]
    pub fn bytes(&self, array: ArrayId) -> &[u8] {
        &self.arrays[array.index()]
    }

    /// Checks a batch against the model without changing it.
    fn check(&self, batch: &DiffBatch) -> Result<(), ApplyError> {
        if batch.version <= self.version {
            return Err(ApplyError::Stale {
                have: self.version,
                got: batch.version,
            });
        }
        let mut lens: [usize; ARRAY_COUNT] = std::array::from_fn(|i| self.len(ArrayId::ALL[i]));
        for d in &batch.diffs {
            match d {
                SceneDiff::Replace { array, bytes, len } => {
                    if bytes.len() != *len as usize * array.record_bytes() {
                        return Err(ApplyError::BadReplace { array: *array });
                    }
                    lens[array.index()] = *len as usize;
                }
                SceneDiff::Write {
                    array,
                    offset,
                    bytes,
                } => {
                    let rb = array.record_bytes();
                    let end = *offset as usize + bytes.len() / rb;
                    if bytes.len() % rb != 0 || end > lens[array.index()] {
                        return Err(ApplyError::BadWrite { array: *array });
                    }
                }
                SceneDiff::LensSet { array, bytes, .. } => {
                    if array.is_plate() || bytes.len() != lens[array.index()] * LENS_ENTRY_BYTES {
                        return Err(ApplyError::BadLensSet { array: *array });
                    }
                }
                SceneDiff::Show { .. }
                | SceneDiff::Floors { .. }
                | SceneDiff::Snapshot(_)
                | SceneDiff::Stage(_) => {}
            }
        }
        Ok(())
    }

    /// Applies a whole batch, or nothing when it is stale or malformed.
    ///
    /// # Errors
    /// [`ApplyError`] says why the batch was refused.
    pub fn apply(&mut self, batch: &DiffBatch) -> Result<(), ApplyError> {
        self.check(batch)?;
        for d in &batch.diffs {
            match d {
                SceneDiff::Replace { array, bytes, .. } => {
                    let a = &mut self.arrays[array.index()];
                    a.clear();
                    a.extend_from_slice(bytes);
                }
                SceneDiff::Write {
                    array,
                    offset,
                    bytes,
                } => {
                    let start = *offset as usize * array.record_bytes();
                    self.arrays[array.index()][start..start + bytes.len()].copy_from_slice(bytes);
                }
                SceneDiff::LensSet { slot, array, bytes } => {
                    let (h, c) = array.slot_offsets(*slot);
                    let rb = array.record_bytes();
                    let a = &mut self.arrays[array.index()];
                    for (rec, e) in a
                        .chunks_exact_mut(rb)
                        .zip(bytes.as_chunks::<LENS_ENTRY_BYTES>().0)
                    {
                        rec[h..h + 4].copy_from_slice(&e[0..4]);
                        rec[c..c + 4].copy_from_slice(&e[4..8]);
                    }
                }
                SceneDiff::Show { slot } => self.shown = Some(*slot),
                SceneDiff::Floors { offset, words } => {
                    let end = *offset as usize + words.len();
                    if self.floors.len() < end {
                        self.floors.resize(end, 0);
                    }
                    self.floors[*offset as usize..end].copy_from_slice(words);
                }
                SceneDiff::Snapshot(s) => self.snapshot = Some(s.clone()),
                SceneDiff::Stage(s) => self.stage = Some(*s),
            }
        }
        self.version = batch.version;
        Ok(())
    }
}

/// The sending side of a diff channel: the scene worker's.
#[derive(Clone, Debug)]
pub struct DiffSender(mpsc::Sender<DiffBatch>);

impl DiffSender {
    /// Sends a batch; never blocks. Returns false when the receiver is gone.
    pub fn send(&self, batch: DiffBatch) -> bool {
        self.0.send(batch).is_ok()
    }
}

/// The receiving side of a diff channel: the frame loop's. It has no
/// blocking call.
#[derive(Debug)]
pub struct DiffReceiver {
    rx: mpsc::Receiver<DiffBatch>,
    /// Version of the last batch handed out.
    last: u64,
}

impl DiffReceiver {
    /// The next batch, if one is waiting; never blocks. Batches whose
    /// version is not above the last one handed out are stale and dropped.
    pub fn try_recv(&mut self) -> Option<DiffBatch> {
        while let Ok(b) = self.rx.try_recv() {
            if b.version > self.last {
                self.last = b.version;
                return Some(b);
            }
        }
        None
    }

    /// Version of the last batch handed out; 0 before any.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.last
    }
}

/// A channel for diff batches.
#[must_use]
pub fn diff_channel() -> (DiffSender, DiffReceiver) {
    let (tx, rx) = mpsc::channel();
    (DiffSender(tx), DiffReceiver { rx, last: 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_ids_index_in_order() {
        for (i, a) in ArrayId::ALL.iter().enumerate() {
            assert_eq!(a.index(), i);
        }
        assert!(ArrayId::DistrictPlates.is_plate() && !ArrayId::ModuleBlocks.is_plate());
        assert_eq!(Slot::A.other(), Slot::B);
    }

    fn replace(array: ArrayId, n: usize, fill: u8) -> SceneDiff {
        SceneDiff::Replace {
            array,
            bytes: vec![fill; n * array.record_bytes()].into(),
            len: n as u32,
        }
    }

    #[test]
    fn a_bad_batch_changes_nothing() {
        let mut m = SceneModel::default();
        let a = ArrayId::ModuleBlocks;
        m.apply(&DiffBatch {
            version: 1,
            diffs: vec![replace(a, 2, 1)],
        })
        .unwrap();
        let bad = DiffBatch {
            version: 2,
            diffs: vec![
                replace(a, 3, 9),
                SceneDiff::Write {
                    array: a,
                    offset: 3,
                    bytes: vec![0; BLOCK_RECORD_BYTES].into(),
                },
            ],
        };
        assert_eq!(m.apply(&bad), Err(ApplyError::BadWrite { array: a }));
        assert_eq!(m.bytes(a), &[1u8; 2 * BLOCK_RECORD_BYTES][..]);
        assert_eq!(m.version, 1);
        // The write fits once the replace in the same batch is counted.
        let good = DiffBatch {
            version: 2,
            diffs: vec![
                replace(a, 4, 9),
                SceneDiff::Write {
                    array: a,
                    offset: 3,
                    bytes: vec![0; BLOCK_RECORD_BYTES].into(),
                },
            ],
        };
        m.apply(&good).unwrap();
        assert_eq!(m.len(a), 4);
        assert_eq!(m.apply(&good), Err(ApplyError::Stale { have: 2, got: 2 }));
        let plate_lens = DiffBatch {
            version: 3,
            diffs: vec![SceneDiff::LensSet {
                slot: Slot::A,
                array: ArrayId::DistrictPlates,
                bytes: Vec::new().into(),
            }],
        };
        assert!(matches!(
            m.apply(&plate_lens),
            Err(ApplyError::BadLensSet { .. })
        ));
    }

    #[test]
    fn receiver_drops_stale_batches_and_never_blocks() {
        let (tx, mut rx) = diff_channel();
        assert!(rx.try_recv().is_none());
        for v in [1, 3, 2, 4] {
            assert!(tx.send(DiffBatch {
                version: v,
                diffs: Vec::new(),
            }));
        }
        let got: Vec<u64> = std::iter::from_fn(|| rx.try_recv())
            .map(|b| b.version)
            .collect();
        assert_eq!(got, vec![1, 3, 4]);
        assert_eq!(rx.version(), 4);
        drop(tx);
        assert!(rx.try_recv().is_none());
    }
}
