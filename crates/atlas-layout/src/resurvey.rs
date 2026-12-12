//! Re-survey advice and the explicit re-survey (SDD 4.3 "Re-survey", story
//! #92).
//!
//! Atlas offers a re-survey when any container is more than 40% empty or
//! more than 10% of the plots have moved since the last survey. It never
//! runs one on its own: [`resurvey`] runs only when the caller asks, changes
//! nothing it was given, and returns both layouts so the interface can show
//! before and after. The caller commits [`ResurveyPreview::after`] only when
//! the user accepts, with [`commit`], and then rewrites the personal lock
//! and the baseline.
//!
//! All arithmetic is integer, in per mille, rounded up. Rounding up makes
//! "more than 400 per mille" exactly "more than 40% of the cells": a
//! container at exactly 40% reads 400 and one more free cell reads 401.
//!
//! Assumptions (decision 0028, story #92):
//! - Every container level counts (module, district, region); the city
//!   itself does not.
//! - "Empty" is the space a re-survey would win back: current inner area
//!   less the inner area a fresh survey of the container's contents needs,
//!   over the current inner area. The free space a survey leaves itself
//!   (rounding, design slack) is not empty, so a fresh survey never offers
//!   another one. (Measured: fresh surveys read 350 to 500 per mille free
//!   by the plain rule.)
//! - Annex and held triggers (SDD 4.3, decision 0030) use
//!   [`LiveLayout::annex_report`] and [`LiveLayout::held_count`]; the held
//!   share is over all plots.
//! - A container with annexes counts as one: its rectangle and all its
//!   annexes together.
//! - The baseline is the layout straight after the last survey, in the lock
//!   format, in a personal `layout.survey` file ([`crate::lock_io`]). A clone
//!   that only has a shared lock has no baseline: the moved share is then
//!   unknown and only the emptiness rule can offer.

use std::cell::Cell;
use std::collections::BTreeMap;

use atlas_core::NodeId;

use crate::live::{BuildError, LiveLayout, Moved, Place};
use crate::lock::Lock;
use crate::model::{ContainerIn, ContainerKind, Layout};
use crate::survey::survey;

/// A container is offered a re-survey when more than this share is empty,
/// per mille (SDD 4.3: 40%).
pub const EMPTY_PER_MILLE: u32 = 400;
/// A re-survey is offered when more than this share of the plots moved
/// since the last survey, per mille (SDD 4.3: 10%).
pub const MOVED_PER_MILLE: u32 = 100;

/// A container is offered a re-survey when it has more annexes than this
/// (SDD 4.3, decision 0030: more than one).
pub const MAX_ANNEXES: usize = 1;
/// A re-survey is offered when annexes make up more than this share of the
/// container area, per mille (SDD 4.3, decision 0030: 10%).
pub const ANNEX_AREA_PER_MILLE: u32 = 100;
/// A re-survey is offered when more than this share of the buildings is
/// drawn smaller than its size, per mille (SDD 4.3, decision 0030: 10%).
pub const HELD_PER_MILLE: u32 = 100;

thread_local! {
    static RESURVEYS: Cell<u64> = const { Cell::new(0) };
}

/// How many times [`resurvey`] has run on this thread. A test aid: nothing in
/// the crate calls it except through this function's callers.
#[doc(hidden)]
#[must_use]
pub fn resurvey_count() -> u64 {
    RESURVEYS.with(Cell::get)
}

/// `part / whole` in per mille, rounded up; 0 when `whole` is 0.
fn per_mille_up(part: u64, whole: u64) -> u32 {
    if whole == 0 {
        return 0;
    }
    u32::try_from((part * 1000).div_ceil(whole)).unwrap_or(u32::MAX)
}

/// Per mille of `now` cells that a container of `ideal` cells would win back.
fn reclaimable(now: u64, ideal: u64) -> u32 {
    per_mille_up(now.saturating_sub(ideal), now)
}

/// Per mille of each container's inner area that a re-survey would win
/// back, sorted by id, for every container of the tree except the city.
///
/// `fresh` is a survey of the current tree. A container's reclaimable
/// space is its current inner area (its rectangle and its annexes together)
/// less the inner area `fresh` gives it, never below zero. The free space a
/// survey itself leaves, from rounding and the design slack, is not counted:
/// a freshly surveyed layout reads 0 everywhere. A container `fresh` does
/// not have is left out.
#[must_use]
pub fn emptiness(live: &LiveLayout, fresh: &Layout) -> Vec<(NodeId, u32)> {
    let area = |r: crate::Rect| u64::from(r.w) * u64::from(r.h);
    let mut out = Vec::new();
    for (&id, c) in &live.conts {
        if live.annex_of.contains_key(&id) || c.rec.kind == ContainerKind::City {
            continue;
        }
        let Some(ideal) = fresh.container(id) else {
            continue;
        };
        let rects = std::iter::once(id).chain(live.annexes.get(&id).into_iter().flatten().copied());
        let now: u64 = rects.map(|r| area(live.conts[&r].occ.inner)).sum();
        let ideal = area(ideal.rect.inner());
        out.push((id, reclaimable(now, ideal)));
    }
    out
}

/// Plots present in the baseline and in `now` whose column or row differs,
/// and plots present in both. A plot in only one is in neither count.
#[must_use]
pub fn moved_since(baseline: &Lock, now: &Layout) -> (u64, u64) {
    let before: BTreeMap<NodeId, (u32, u32)> = baseline
        .plots
        .iter()
        .map(|p| (p.id, (p.col, p.row)))
        .collect();
    let (mut moved, mut common) = (0, 0);
    for p in &now.plots {
        if let Some(&pos) = before.get(&p.node) {
            common += 1;
            if pos != (p.col, p.row) {
                moved += 1;
            }
        }
    }
    (moved, common)
}

/// What the interface needs to decide whether to offer a re-survey.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResurveyAdvice {
    /// The emptiest container by reclaimable space and its share, per
    /// mille; the lowest id among equals. `None` when there is no container
    /// but the city.
    pub emptiest: Option<(NodeId, u32)>,
    /// Plain free-cell share of every container's inner area, per mille,
    /// sorted by id, annex rectangles counted with their container. Not used
    /// by `offer`; here so the reading of "empty" can be changed without new
    /// code.
    pub raw_free: Vec<(NodeId, u32)>,
    /// Share of plots moved since the last survey, per mille; `None` when
    /// this machine has no baseline.
    pub moved_per_mille: Option<u32>,
    /// The container with the most annexes and their number; `None` when
    /// there are no annexes.
    pub most_annexes: Option<(NodeId, usize)>,
    /// Annex area over container area, per mille.
    pub annex_area_per_mille: u32,
    /// Buildings drawn smaller than their size, per mille of all buildings.
    pub held_per_mille: u32,
    /// Any of the five triggers of SDD 4.3 fires: more than
    /// [`EMPTY_PER_MILLE`] reclaimable, more than [`MOVED_PER_MILLE`] moved,
    /// more than [`MAX_ANNEXES`] annexes on one container, annexes over
    /// [`ANNEX_AREA_PER_MILLE`], held over [`HELD_PER_MILLE`].
    pub offer: bool,
}

/// The advice for `live`, whose tree is `tree`, against the baseline of the
/// last survey, if this machine has one. Reads only. It surveys `tree` once
/// to know what a re-survey would need, so call it when the interface
/// refreshes (after a batch, never per frame); [`advice_against`] takes that
/// survey.
#[must_use]
pub fn advice(live: &LiveLayout, tree: &ContainerIn, baseline: Option<&Lock>) -> ResurveyAdvice {
    advice_against(live, &survey(tree), baseline)
}

/// The plain free-cell share per container: see [`ResurveyAdvice::raw_free`].
fn raw_free(live: &LiveLayout) -> Vec<(NodeId, u32)> {
    let mut out = Vec::new();
    for (&id, c) in &live.conts {
        if live.annex_of.contains_key(&id) || c.rec.kind == ContainerKind::City {
            continue;
        }
        let (mut free, mut area) = (0u64, 0u64);
        let rects = std::iter::once(id).chain(live.annexes.get(&id).into_iter().flatten().copied());
        for r in rects {
            let o = &live.conts[&r].occ;
            free += o.free.iter().map(|&f| u64::from(f)).sum::<u64>();
            area += u64::from(o.inner.w) * u64::from(o.inner.h);
        }
        out.push((id, per_mille_up(free, area)));
    }
    out
}

/// [`advice`] with the survey of the current tree already made.
#[must_use]
pub fn advice_against(
    live: &LiveLayout,
    fresh: &Layout,
    baseline: Option<&Lock>,
) -> ResurveyAdvice {
    let emptiest = emptiness(live, fresh).into_iter().fold(
        None,
        |best: Option<(NodeId, u32)>, e| match best {
            Some(b) if b.1 >= e.1 => Some(b),
            _ => Some(e),
        },
    );
    let moved_per_mille = baseline.map(|b| {
        let (moved, common) = moved_since(b, &live.layout());
        per_mille_up(moved, common)
    });
    let report = live.annex_report();
    let most_annexes =
        report
            .per_container
            .iter()
            .fold(None, |best: Option<(NodeId, usize)>, c| match best {
                Some(b) if b.1 >= c.annexes => Some(b),
                _ => Some((c.container, c.annexes)),
            });
    let annex_area_per_mille = per_mille_up(report.annex_area, report.container_area);
    let held_per_mille = per_mille_up(live.held_count() as u64, live.plot_count() as u64);
    let offer = emptiest.is_some_and(|(_, e)| e > EMPTY_PER_MILLE)
        || moved_per_mille.is_some_and(|m| m > MOVED_PER_MILLE)
        || most_annexes.is_some_and(|(_, n)| n > MAX_ANNEXES)
        || annex_area_per_mille > ANNEX_AREA_PER_MILLE
        || held_per_mille > HELD_PER_MILLE;
    ResurveyAdvice {
        emptiest,
        raw_free: raw_free(live),
        moved_per_mille,
        most_annexes,
        annex_area_per_mille,
        held_per_mille,
        offer,
    }
}

/// Both layouts of an explicit re-survey. Nothing has been applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResurveyPreview {
    /// The layout as it is now.
    pub before: Layout,
    /// A fresh survey of the tree: what the city becomes if accepted.
    pub after: Layout,
    /// Every file whose place or bucket differs, and files in only one
    /// layout, sorted by id. `from` is the place in `before`, `to` in
    /// `after`.
    pub moved: Vec<Moved>,
}

/// Re-surveys `tree` on request: [`survey`] of the tree next to the current
/// layout. Changes nothing, on disk or in memory.
#[must_use]
pub fn resurvey(tree: &ContainerIn, current: &Layout) -> ResurveyPreview {
    RESURVEYS.with(|c| c.set(c.get() + 1));
    let after = survey(tree);
    let place =
        |l: &Layout, id: NodeId| -> Option<Place> { l.plot(id).map(|p| (p.col, p.row, p.bucket)) };
    let mut ids: Vec<NodeId> = current
        .plots
        .iter()
        .chain(&after.plots)
        .map(|p| p.node)
        .collect();
    ids.sort();
    ids.dedup();
    let moved = ids
        .into_iter()
        .filter_map(|node| {
            let (from, to) = (place(current, node), place(&after, node));
            (from != to).then_some(Moved { node, from, to })
        })
        .collect();
    ResurveyPreview {
        before: current.clone(),
        after,
        moved,
    }
}

/// Accepts a preview: the live layout of the new survey and the new
/// baseline. The caller then writes the personal lock
/// ([`crate::lock::Lock::from`] of the layout) and the baseline
/// ([`crate::lock_io::save_baseline`]). A shared lock is not touched:
/// sharing stays an explicit act.
pub fn commit(
    preview: ResurveyPreview,
    tree: &ContainerIn,
) -> Result<(LiveLayout, Lock), BuildError> {
    let baseline = Lock::from(&preview.after);
    let live = LiveLayout::from_layout(preview.after, tree)?;
    Ok((live, baseline))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forty_percent_exactly_does_not_offer_one_cell_more_does() {
        for scale in [1u64, 7, 1000, 123_457] {
            let now = 1000 * scale;
            // Exactly 40% reclaimable.
            assert_eq!(reclaimable(now, 600 * scale), EMPTY_PER_MILLE);
            // One cell more.
            assert!(reclaimable(now, 600 * scale - 1) > EMPTY_PER_MILLE);
            // One cell fewer.
            assert!(reclaimable(now, 600 * scale + 1) <= EMPTY_PER_MILLE);
        }
    }

    #[test]
    fn no_area_reads_zero_and_ideal_above_now_reads_zero() {
        assert_eq!(per_mille_up(0, 0), 0);
        assert_eq!(reclaimable(10, 12), 0);
    }

    #[test]
    fn annex_and_held_shares_are_exact_at_ten_percent() {
        for scale in [1u64, 13, 1000] {
            let whole = 1000 * scale;
            assert_eq!(per_mille_up(100 * scale, whole), ANNEX_AREA_PER_MILLE);
            assert!(per_mille_up(100 * scale + 1, whole) > ANNEX_AREA_PER_MILLE);
            assert_eq!(per_mille_up(100 * scale, whole), HELD_PER_MILLE);
            assert!(per_mille_up(100 * scale + 1, whole) > HELD_PER_MILLE);
        }
        assert_eq!(MAX_ANNEXES, 1);
    }
}
