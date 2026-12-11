//! The first survey of SDD 4.3 for a real container tree.
//!
//! [`survey`] turns a [`ContainerIn`] tree into a [`Layout`]: step 1 orders
//! the children of every container, steps 2 to 4 pack them bottom-up with
//! the rules in [`crate::pack`], and a last pass makes every position
//! absolute. Everything is integer arithmetic and every sort is total, so the
//! same tree gives the same `Layout` on every system, whatever order the
//! children were supplied in.
//!
//! Assumptions where the SDD is open (decision 0028):
//! - The free-space factor is the formula's 1.12, which leaves about 10.7%
//!   free, not the 12% of the prose (QUESTIONS item 9).
//! - The city has no border. Its north-south extent is the step 2 width of
//!   its children (tallest child as the "widest") and it grows east; bordered
//!   rectangles are what is counted (QUESTIONS item 6).
//! - A region is one more container level, packed by the ordinary rule with
//!   a one-cell border.
//! - Pinned children come first, in pin order, then the unpinned ones.
//!
//! A file or container with no commit time (no git) must carry
//! `first_commit = i64::MAX`, so it sorts after every dated sibling and falls
//! through to path order (SDD 21). Sibling node ids must be unique.
//!
//! The recursion does not care about levels: a container packs its
//! sub-containers and its own files together, in step 1 order. The root is
//! always packed with the city rule, whatever its `kind`.

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};
use crate::model::{ContainerIn, ContainerKind, ContainerRec, FileIn, Layout, PlotRec};
use crate::pack::{pack_city_with, pack_container_with};

/// The constants of the first survey that are still open questions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurveyRules {
    /// A container's content area is at least `slack_num / slack_den` times
    /// its children's area (SDD 4.3 step 2). A zero denominator counts as 1.
    pub slack_num: u64,
    pub slack_den: u64,
}

impl Default for SurveyRules {
    fn default() -> Self {
        SurveyRules {
            slack_num: crate::pack::SLACK_NUM,
            slack_den: crate::pack::SLACK_DEN,
        }
    }
}

/// The first survey with the default rules.
#[must_use]
pub fn survey(tree: &ContainerIn) -> Layout {
    survey_with(tree, &SurveyRules::default())
}

/// The first survey. An empty tree (no files, no sub-containers) gives the
/// single empty plot of SDD 21: extent (1, 1), only the root container, no
/// plots.
#[must_use]
pub fn survey_with(tree: &ContainerIn, rules: &SurveyRules) -> Layout {
    let mut out = Out::default();
    let (w, h) = place(tree, None, rules, &raw_bucket, &mut out);
    let extent = (w.max(1), h.max(1));
    // The root record is the first one pushed.
    out.containers[0].rect = Rect {
        col: 0,
        row: 0,
        w: extent.0,
        h: extent.1,
    };
    Layout::new(extent, out.containers, out.plots)
}

/// The first-survey bucket of a file: no history, no hysteresis.
fn raw_bucket(f: &FileIn) -> Bucket {
    Bucket::next(None, f.measure)
}

/// Lays out a new container `c` with parent `parent` by the first survey
/// with the default rules, for the rules for change (`crate::live_container`).
/// Returns its size (border included) and its records, with positions
/// relative to its own top-left corner. `bucket` gives each file's bucket.
pub(crate) fn place_subtree(
    c: &ContainerIn,
    parent: NodeId,
    bucket: &dyn Fn(&FileIn) -> Bucket,
) -> ((u32, u32), Vec<ContainerRec>, Vec<PlotRec>) {
    let mut out = Out::default();
    let size = place(c, Some(parent), &SurveyRules::default(), bucket, &mut out);
    (size, out.containers, out.plots)
}

#[derive(Default)]
struct Out {
    containers: Vec<ContainerRec>,
    plots: Vec<PlotRec>,
}

/// One child of a container, either kind, with its step 1 sort key.
#[derive(Clone, Copy)]
enum Child<'a> {
    Container(&'a ContainerIn),
    File(&'a FileIn),
}

/// Step 1 key: pinned first in pin order, then role (districts only; other
/// children get 0, which only matters if a caller mixes districts with files
/// or other kinds in one container, which the tree of #87 never does), then
/// first commit, then path bytes, then node id so the order is total.
pub(crate) type Key<'a> = ((u8, u32), u8, i64, &'a [u8], NodeId);

/// The step 1 key of a file. The rules for change (`crate::live`) use the
/// same function, so a live container keeps the survey's order.
pub(crate) fn file_key(first_commit: i64, path: &[u8], id: NodeId) -> Key<'_> {
    ((1, 0), 0, first_commit, path, id)
}

/// The step 1 key of a container.
pub(crate) fn container_key(c: &ContainerIn) -> Key<'_> {
    (
        c.pinned_order.map_or((1, 0), |p| (0, p)),
        if c.kind == ContainerKind::District {
            c.role as u8
        } else {
            0
        },
        c.first_commit,
        &c.path,
        c.id,
    )
}

impl<'a> Child<'a> {
    fn key(self) -> Key<'a> {
        match self {
            Child::Container(c) => container_key(c),
            Child::File(f) => file_key(f.first_commit, &f.path, f.id),
        }
    }
}

/// Lays out `c` and everything under it, appending records with positions
/// relative to `c`'s own top-left corner. Returns `c`'s size, border
/// included (no border for the root).
fn place(
    c: &ContainerIn,
    parent: Option<NodeId>,
    rules: &SurveyRules,
    bucket: &dyn Fn(&FileIn) -> Bucket,
    out: &mut Out,
) -> (u32, u32) {
    let is_root = parent.is_none();
    let self_index = out.containers.len();
    out.containers.push(ContainerRec {
        node: c.id,
        kind: c.kind,
        parent,
        rect: Rect::default(),
    });

    // Step 1.
    let mut children: Vec<Child<'_>> = c
        .children
        .iter()
        .map(Child::Container)
        .chain(c.files.iter().map(Child::File))
        .collect();
    children.sort_unstable_by_key(|ch| ch.key());

    // Step 4, bottom-up: size every child. A sub-container's records occupy
    // a contiguous range of `out.containers` and `out.plots`.
    let mut sizes = Vec::with_capacity(children.len());
    let mut spans = Vec::with_capacity(children.len());
    for ch in &children {
        match *ch {
            Child::Container(sub) => {
                let c0 = out.containers.len();
                let p0 = out.plots.len();
                sizes.push(place(sub, Some(c.id), rules, bucket, out));
                spans.push(Some((c0..out.containers.len(), p0..out.plots.len())));
            }
            Child::File(f) => {
                let side = bucket(f).side();
                sizes.push((side, side));
                spans.push(None);
            }
        }
    }

    // Steps 2 and 3.
    let packed = if is_root {
        pack_city_with(&sizes, rules)
    } else {
        pack_container_with(&sizes, rules)
    };
    let border = u32::from(!is_root);

    // Move each child's records into this container's frame.
    for (i, ch) in children.iter().enumerate() {
        let (col, row) = packed.positions[i];
        let (col, row) = (col + border, row + border);
        match *ch {
            Child::Container(_) => {
                let (cs, ps) = spans[i].clone().expect("container child has a span");
                for r in &mut out.containers[cs] {
                    r.rect.col += col;
                    r.rect.row += row;
                }
                for p in &mut out.plots[ps] {
                    p.col += col;
                    p.row += row;
                }
            }
            Child::File(f) => out.plots.push(PlotRec {
                node: f.id,
                parent: c.id,
                col,
                row,
                bucket: bucket(f),
            }),
        }
    }

    let size = (packed.width + 2 * border, packed.height + 2 * border);
    out.containers[self_index].rect = Rect {
        col: 0,
        row: 0,
        w: size.0,
        h: size.1,
    };
    size
}
