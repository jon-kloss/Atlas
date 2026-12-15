//! Focus ribbons (#536, SDD 6.5): the exact connections of one selection.
//!
//! A focus is one end on the map: a building, or a module, district or
//! region. Each edge between a building inside it and a building outside it
//! becomes one ribbon from the focus to that building, routed along the
//! containment tree like a highway. Edges inside the focus are not drawn.
//!
//! The cap holds here too ([`MAX_RIBBONS`] by default): past it, the
//! weakest far ends are grouped by their container, module first, then
//! district, then region, so many small connections into one district
//! become one ribbon to it while the strong ones stay exact (`cap.rs`). A
//! far end whose container holds the focus itself cannot be grouped
//! without meeting it: its ribbon is dropped and counted, and the building
//! stays lit.
//!
//! Pure and deterministic like the rest of the module: the same edges give
//! the same ribbons in the same order.

use atlas_core::{Confidence, EdgeKind};
use atlas_layout::City;

use super::route::Tree;
use super::{
    ConfidenceClass, ContainerLevel, ContainerRef, Direction, Drop, FxMap, KIND_COUNT, MAX_RIBBONS,
    Ribbon, width_for,
};

/// One edge between the focus and a building outside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FocusEdge {
    /// The building at the far end (an index into [`City::buildings`]).
    pub other: u32,
    /// The focus uses `other` (an edge out of the focus); otherwise `other`
    /// uses the focus.
    pub outbound: bool,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

/// What a focus view takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusParams {
    /// Count Possible edges (off by default, SDD 6.2).
    pub include_possible: bool,
    /// The most ribbons; [`MAX_RIBBONS`] by default.
    pub cap: usize,
}

impl Default for FocusParams {
    fn default() -> FocusParams {
        FocusParams {
            include_possible: false,
            cap: MAX_RIBBONS,
        }
    }
}

/// Counts of one focus view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FocusStats {
    /// Far buildings before the cap.
    pub far: u32,
    /// Far ends the cap grouped into a container (each lift counts once).
    pub grouped: u32,
    /// Far ends the cap dropped (their container holds the focus, or they
    /// had no parent left), and their count.
    pub dropped_ends: u32,
    pub dropped: u64,
    /// Count left out as Possible.
    pub left_out_possible: u64,
    /// Count of edges whose far end is inside the focus (not drawn).
    pub inside: u64,
    /// Edges naming a building outside the city (skipped).
    pub unplaced: u64,
}

/// The ribbons of a focus, strongest first (count, then far end).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FocusSet {
    pub ribbons: Vec<Ribbon>,
    pub stats: FocusStats,
}

/// Whether `c` is `focus` or inside it.
fn inside(tree: &Tree<'_>, focus: ContainerRef, c: ContainerRef) -> bool {
    tree.ancestor_at(c, focus.level()) == Some(focus)
}

/// The ribbons from `focus` to the far ends of `edges` in `city`. An edge
/// whose far end is inside the focus, or names no building, is counted
/// and skipped.
#[must_use]
pub fn focus_ribbons(
    city: &City,
    focus: ContainerRef,
    edges: &[FocusEdge],
    p: &FocusParams,
) -> FocusSet {
    let tree = Tree::new(city);
    let mut stats = FocusStats::default();
    let far_of = |e: &FocusEdge, stats: &mut FocusStats| -> Option<ContainerRef> {
        let c = u64::from(e.count);
        if e.other as usize >= city.buildings.len() {
            stats.unplaced += c;
            return None;
        }
        if !p.include_possible && e.confidence == Confidence::Possible {
            stats.left_out_possible += c;
            return None;
        }
        let far = ContainerRef::new(ContainerLevel::Building, e.other);
        if inside(&tree, focus, far) {
            stats.inside += c;
            return None;
        }
        Some(far)
    };

    // Totals per far end; the key is the far end's bits.
    let mut totals: FxMap<u64, u64> = FxMap::default();
    for e in edges {
        if let Some(far) = far_of(e, &mut stats) {
            *totals.entry(u64::from(far.bits())).or_insert(0) += u64::from(e.count);
        }
    }
    stats.far = totals.len() as u32;

    // Group a far end into its parent; it meets the focus when that parent
    // holds the focus.
    let lift = |k: u64| -> Result<u64, Drop> {
        let c = ContainerRef::from_bits(k as u32);
        let up = tree.parent(c).ok_or(Drop::Top)?;
        if tree.ancestor_at(focus, up.level()) == Some(up) {
            return Err(Drop::Met);
        }
        Ok(u64::from(up.bits()))
    };
    let out = super::cap::cap(totals, p.cap, lift);
    stats.grouped = out.merged;
    stats.dropped_ends = out.met_pairs + out.top_pairs;
    stats.dropped = out.met + out.top;

    #[derive(Default)]
    struct Agg {
        kinds: [u64; KIND_COUNT],
        possible: u64,
        likely: u64,
        strong: u64,
        outbound: u64,
        inbound: u64,
    }
    let mut agg: FxMap<u64, Agg> = FxMap::default();
    let mut scratch = FocusStats::default();
    for e in edges {
        let Some(far) = far_of(e, &mut scratch) else {
            continue;
        };
        let mut key = u64::from(far.bits());
        let kept = loop {
            if out.kept.contains_key(&key) {
                break true;
            }
            match lift(key) {
                Ok(up) => key = up,
                Err(_) => break false,
            }
        };
        if !kept {
            continue;
        }
        let c = u64::from(e.count);
        let g = agg.entry(key).or_default();
        g.kinds[usize::from(e.kind.value())] += c;
        match e.confidence {
            Confidence::Possible => g.possible += c,
            Confidence::Likely => g.likely += c,
            _ => g.strong += c,
        }
        if e.outbound {
            g.outbound += c;
        } else {
            g.inbound += c;
        }
    }

    let mut ribbons: Vec<Ribbon> = agg
        .into_iter()
        .map(|(key, g)| {
            let total = g.possible + g.likely + g.strong;
            let far = ContainerRef::from_bits(key as u32);
            // The lower end first, as in every ribbon record.
            let (from, to) = if focus <= far {
                (focus, far)
            } else {
                (far, focus)
            };
            let (ends, controls, control_count) = tree.route(from, to);
            let kind = (0..KIND_COUNT)
                .max_by_key(|&i| (g.kinds[i], std::cmp::Reverse(i)))
                .and_then(|i| EdgeKind::from_value(i as u8))
                .unwrap_or(EdgeKind::Imports);
            let class = if g.possible * 2 >= total {
                ConfidenceClass::Dashed
            } else if g.likely * 2 > total {
                ConfidenceClass::Thin
            } else {
                ConfidenceClass::Solid
            };
            // Forward runs from `from` to `to`: out of the focus when the
            // focus is `from`.
            let (towards_from, towards_to) = if from == focus {
                (g.inbound, g.outbound)
            } else {
                (g.outbound, g.inbound)
            };
            let direction = match (towards_to > 0, towards_from > 0) {
                (true, true) => Direction::Both,
                (true, false) => Direction::Forward,
                _ => Direction::Backward,
            };
            let count = u32::try_from(total).unwrap_or(u32::MAX);
            Ribbon {
                from,
                to,
                ends,
                controls,
                control_count,
                kind,
                class,
                direction,
                count,
                width: width_for(count),
            }
        })
        .collect();
    ribbons.sort_by(|x, y| {
        y.count
            .cmp(&x.count)
            .then(x.from.cmp(&y.from))
            .then(x.to.cmp(&y.to))
    });
    FocusSet { ribbons, stats }
}
