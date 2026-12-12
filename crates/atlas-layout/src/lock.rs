//! The lock file (SDD 4.3, story #89): text form of a layout, pure code.
//!
//! ```text
//! atlas-layout 1
//! x <w> <h>
//! c <id> <col> <row> <w> <h>            one per container of the tree
//! a <annex> <container> <col> <row> <w> <h>   one per annex
//! p <id> <col> <row> <bucket>           one per file
//! ```
//!
//! Ids are 16 lower-case hex digits, numbers decimal, coordinates absolute
//! city cells. The writer emits `\n` only, no trailing spaces, and the
//! sections in this order, each sorted by id. The reader also takes `\r\n`,
//! a byte-order mark, a missing final newline and any line order.
//!
//! A line holds no kind and no parent, so a lock alone is a [`Lock`]: plain
//! records. [`reconcile`] joins it with the current tree, which supplies
//! kinds and parents, and yields the [`Layout`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};
use crate::live::{BuildError, ContainerOcc, inner_of, plot_rect};
use crate::model::{AnnexRec, ContainerIn, ContainerRec, Layout, PlotRec};

/// First line of every lock file.
pub const HEADER: &str = "atlas-layout 1";

/// A container line: the rectangle in absolute cells, border included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockContainer {
    pub id: NodeId,
    pub col: u32,
    pub row: u32,
    pub w: u32,
    pub h: u32,
}

/// A plot line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockPlot {
    pub id: NodeId,
    pub col: u32,
    pub row: u32,
    pub bucket: u8,
}

/// The records of a lock file, each vector sorted by id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lock {
    pub extent: (u32, u32),
    pub containers: Vec<LockContainer>,
    pub annexes: Vec<AnnexRec>,
    pub plots: Vec<LockPlot>,
}

impl From<&Layout> for Lock {
    fn from(l: &Layout) -> Lock {
        let mut containers: Vec<LockContainer> = l
            .containers
            .iter()
            .filter(|c| l.annex(c.node).is_none())
            .map(|c| LockContainer {
                id: c.node,
                col: c.rect.col,
                row: c.rect.row,
                w: c.rect.w,
                h: c.rect.h,
            })
            .collect();
        let mut annexes = l.annexes.clone();
        let mut plots: Vec<LockPlot> = l
            .plots
            .iter()
            .map(|p| LockPlot {
                id: p.node,
                col: p.col,
                row: p.row,
                bucket: p.bucket.0,
            })
            .collect();
        containers.sort_by_key(|c| c.id);
        annexes.sort_by_key(|a| a.annex);
        plots.sort_by_key(|p| p.id);
        Lock {
            extent: l.extent,
            containers,
            annexes,
            plots,
        }
    }
}

/// The lock text of a layout. Identical on every system and every run.
#[must_use]
pub fn to_lock(layout: &Layout) -> String {
    Lock::from(layout).to_text()
}

const HEX: &[u8; 16] = b"0123456789abcdef";

fn push_id(out: &mut Vec<u8>, id: NodeId) {
    for shift in (0..16).rev() {
        out.push(HEX[((id.0 >> (shift * 4)) & 15) as usize]);
    }
}

fn push_num(out: &mut Vec<u8>, mut n: u32) {
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[i..]);
}

impl Lock {
    /// The lock text: `\n` line ends, no trailing spaces, fixed order.
    #[must_use]
    pub fn to_text(&self) -> String {
        let lines = 2 + self.containers.len() + self.annexes.len() + self.plots.len();
        let mut out: Vec<u8> = Vec::with_capacity(lines * 32);
        out.extend_from_slice(HEADER.as_bytes());
        out.extend_from_slice(b"\nx ");
        push_num(&mut out, self.extent.0);
        out.push(b' ');
        push_num(&mut out, self.extent.1);
        out.push(b'\n');
        for c in &self.containers {
            out.extend_from_slice(b"c ");
            push_id(&mut out, c.id);
            for n in [c.col, c.row, c.w, c.h] {
                out.push(b' ');
                push_num(&mut out, n);
            }
            out.push(b'\n');
        }
        for a in &self.annexes {
            out.extend_from_slice(b"a ");
            push_id(&mut out, a.annex);
            out.push(b' ');
            push_id(&mut out, a.container);
            for n in [a.col, a.row, a.w, a.h] {
                out.push(b' ');
                push_num(&mut out, n);
            }
            out.push(b'\n');
        }
        for p in &self.plots {
            out.extend_from_slice(b"p ");
            push_id(&mut out, p.id);
            for n in [p.col, p.row, u32::from(p.bucket)] {
                out.push(b' ');
                push_num(&mut out, n);
            }
            out.push(b'\n');
        }
        String::from_utf8(out).expect("only ASCII is written")
    }
}

/// Why a line was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockReason {
    /// The file is empty.
    Empty,
    /// The first line is not `atlas-layout 1`.
    BadHeader,
    /// The header names a version this build does not read.
    UnsupportedVersion,
    /// The line does not start with `x`, `c`, `a` or `p`, or is blank.
    UnknownLine,
    /// A wrong number of fields for the line type.
    FieldCount,
    /// An id that is not 16 lower-case hex digits.
    BadId,
    /// A number that is not decimal or does not fit.
    BadNumber,
    /// A bucket above 7.
    BadBucket,
    /// A rectangle with no area, one that ends past the cell range or the
    /// city's extent, or an extent over 2^31 cells.
    BadRect,
    /// The id was already used by another line.
    DuplicateId,
    /// A second `x` line.
    DuplicateExtent,
    /// No `x` line.
    MissingExtent,
    /// An annex line whose container has no `c` line.
    UnknownContainer,
}

impl LockReason {
    fn text(self) -> &'static str {
        match self {
            LockReason::Empty => "empty file",
            LockReason::BadHeader => "not an Atlas layout lock (bad header)",
            LockReason::UnsupportedVersion => "unsupported lock version",
            LockReason::UnknownLine => "unknown or blank line",
            LockReason::FieldCount => "wrong number of fields",
            LockReason::BadId => "id is not 16 lower-case hex digits",
            LockReason::BadNumber => "not a decimal number that fits",
            LockReason::BadBucket => "bucket above 7",
            LockReason::BadRect => "rectangle is empty or past the cell range",
            LockReason::DuplicateId => "id used twice",
            LockReason::DuplicateExtent => "second extent line",
            LockReason::MissingExtent => "no extent line",
            LockReason::UnknownContainer => "annex of a container with no line",
        }
    }
}

/// A refused lock file: the 1-based line and the reason. A reason about the
/// whole file (empty, missing extent) names the last line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockError {
    pub line: usize,
    pub reason: LockReason,
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "lock line {}: {}", self.line, self.reason.text())
    }
}

impl std::error::Error for LockError {}

fn hex_id(s: &[u8]) -> Option<NodeId> {
    if s.len() != 16 {
        return None;
    }
    let mut v = 0u64;
    for &b in s {
        let d = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            _ => return None,
        };
        v = (v << 4) | u64::from(d);
    }
    Some(NodeId(v))
}

fn dec(s: &[u8]) -> Option<u32> {
    if s.is_empty() || s.len() > 10 {
        return None;
    }
    let mut v = 0u64;
    for &b in s {
        if !b.is_ascii_digit() {
            return None;
        }
        v = v * 10 + u64::from(b - b'0');
    }
    u32::try_from(v).ok()
}

/// Reads lock text. Never panics, whatever the input.
pub fn parse_lock(text: &str) -> Result<Lock, LockError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.split('\n').enumerate();
    let err = |line: usize, reason| LockError {
        line: line + 1,
        reason,
    };
    let Some((_, first)) = lines.next() else {
        return Err(err(0, LockReason::Empty));
    };
    let first = first.strip_suffix('\r').unwrap_or(first);
    if first.is_empty() && text.is_empty() {
        return Err(err(0, LockReason::Empty));
    }
    if first != HEADER {
        let reason = if first.starts_with("atlas-layout ") {
            LockReason::UnsupportedVersion
        } else {
            LockReason::BadHeader
        };
        return Err(err(0, reason));
    }
    let mut lock = Lock::default();
    let mut have_extent = false;
    let mut ids: BTreeSet<NodeId> = BTreeSet::new();
    let mut annex_lines: Vec<(usize, NodeId)> = Vec::new();
    let mut last = 0;
    // The furthest cell any record reaches, with its line.
    let mut reach = ((0u32, 0usize), (0u32, 0usize));
    let rest: Vec<(usize, &str)> = lines.collect();
    let n = rest.len();
    for (k, (i, raw)) in rest.into_iter().enumerate() {
        last = i;
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() && k + 1 == n {
            // The newline that ends the file.
            last = i.saturating_sub(1);
            break;
        }
        let f: Vec<&[u8]> = line.as_bytes().split(|&b| b == b' ').collect();
        let want = match f[0] {
            b"x" => 3,
            b"c" => 6,
            b"a" => 7,
            b"p" => 5,
            _ => return Err(err(i, LockReason::UnknownLine)),
        };
        if f.len() != want {
            return Err(err(i, LockReason::FieldCount));
        }
        let id = |s: &[u8]| hex_id(s).ok_or(err(i, LockReason::BadId));
        let num = |s: &[u8]| dec(s).ok_or(err(i, LockReason::BadNumber));
        let rect = |col: u32, row: u32, w: u32, h: u32| {
            if w == 0 || h == 0 || col.checked_add(w).is_none() || row.checked_add(h).is_none() {
                Err(err(i, LockReason::BadRect))
            } else {
                Ok(())
            }
        };
        let mut note = |col: u32, row: u32, w: u32, h: u32| {
            if col + w > reach.0.0 {
                reach.0 = (col + w, i);
            }
            if row + h > reach.1.0 {
                reach.1 = (row + h, i);
            }
        };
        match f[0] {
            b"x" => {
                if have_extent {
                    return Err(err(i, LockReason::DuplicateExtent));
                }
                have_extent = true;
                lock.extent = (num(f[1])?, num(f[2])?);
            }
            b"c" => {
                let c = LockContainer {
                    id: id(f[1])?,
                    col: num(f[2])?,
                    row: num(f[3])?,
                    w: num(f[4])?,
                    h: num(f[5])?,
                };
                rect(c.col, c.row, c.w, c.h)?;
                note(c.col, c.row, c.w, c.h);
                if !ids.insert(c.id) {
                    return Err(err(i, LockReason::DuplicateId));
                }
                lock.containers.push(c);
            }
            b"a" => {
                let a = AnnexRec {
                    annex: id(f[1])?,
                    container: id(f[2])?,
                    col: num(f[3])?,
                    row: num(f[4])?,
                    w: num(f[5])?,
                    h: num(f[6])?,
                };
                rect(a.col, a.row, a.w, a.h)?;
                note(a.col, a.row, a.w, a.h);
                if !ids.insert(a.annex) {
                    return Err(err(i, LockReason::DuplicateId));
                }
                annex_lines.push((i, a.container));
                lock.annexes.push(a);
            }
            _ => {
                let p = LockPlot {
                    id: id(f[1])?,
                    col: num(f[2])?,
                    row: num(f[3])?,
                    bucket: 0,
                };
                let b = num(f[4])?;
                if b > 7 {
                    return Err(err(i, LockReason::BadBucket));
                }
                let side = b + 1;
                if p.col.checked_add(side).is_none() || p.row.checked_add(side).is_none() {
                    return Err(err(i, LockReason::BadRect));
                }
                note(p.col, p.row, side, side);
                if !ids.insert(p.id) {
                    return Err(err(i, LockReason::DuplicateId));
                }
                lock.plots.push(LockPlot {
                    bucket: b as u8,
                    ..p
                });
            }
        }
    }
    if !have_extent {
        return Err(err(last, LockReason::MissingExtent));
    }
    // Nothing may lie outside the city, and the city must be of a size a
    // bitmap can hold (2^31 cells): a damaged file cannot ask for more.
    if u64::from(lock.extent.0) * u64::from(lock.extent.1) > 1 << 31 {
        return Err(err(last, LockReason::BadRect));
    }
    if reach.0.0 > lock.extent.0 {
        return Err(err(reach.0.1, LockReason::BadRect));
    }
    if reach.1.0 > lock.extent.1 {
        return Err(err(reach.1.1, LockReason::BadRect));
    }
    lock.containers.sort_by_key(|c| c.id);
    lock.annexes.sort_by_key(|a| a.annex);
    lock.plots.sort_by_key(|p| p.id);
    for (i, container) in annex_lines {
        if lock
            .containers
            .binary_search_by_key(&container, |c| c.id)
            .is_err()
        {
            return Err(err(i, LockReason::UnknownContainer));
        }
    }
    Ok(lock)
}

/// A lock joined with a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reconciled {
    /// Every tree node the lock places, with kinds and parents from the
    /// tree. Complete when `missing` is empty; then
    /// [`crate::LiveLayout::from_layout`] takes it.
    pub layout: Layout,
    /// Containers and files of the tree that the lock does not list, sorted:
    /// the rules for change place these.
    pub missing: Vec<NodeId>,
    /// Ids the lock lists that the tree does not have, sorted. Their cells
    /// are free in `layout`. Annexes that held nothing left are listed too.
    pub unknown: Vec<NodeId>,
}

/// Joins `lock` with `tree`, drops what the tree no longer has, and checks
/// that what remains lies inside its parent and does not overlap.
pub fn reconcile(lock: &Lock, tree: &ContainerIn) -> Result<Reconciled, BuildError> {
    // Tree facts: kind and parent of containers, module of files.
    let mut cont: BTreeMap<NodeId, (crate::ContainerKind, Option<NodeId>)> = BTreeMap::new();
    let mut file_parent: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    let mut stack: Vec<(&ContainerIn, Option<NodeId>)> = vec![(tree, None)];
    while let Some((c, parent)) = stack.pop() {
        if file_parent.contains_key(&c.id) || cont.insert(c.id, (c.kind, parent)).is_some() {
            return Err(BuildError::Duplicate(c.id));
        }
        for f in &c.files {
            if file_parent.insert(f.id, c.id).is_some() || cont.contains_key(&f.id) {
                return Err(BuildError::Duplicate(f.id));
            }
        }
        for s in &c.children {
            stack.push((s, Some(c.id)));
        }
    }
    let mut unknown: Vec<NodeId> = Vec::new();
    let mut recs: Vec<ContainerRec> = Vec::new();
    let mut kept_c: BTreeSet<NodeId> = BTreeSet::new();
    for c in &lock.containers {
        match cont.get(&c.id) {
            Some(&(kind, parent)) => {
                kept_c.insert(c.id);
                recs.push(ContainerRec {
                    node: c.id,
                    kind,
                    parent,
                    rect: Rect {
                        col: c.col,
                        row: c.row,
                        w: c.w,
                        h: c.h,
                    },
                });
            }
            None => unknown.push(c.id),
        }
    }
    let mut annexes: Vec<AnnexRec> = Vec::new();
    for a in &lock.annexes {
        if kept_c.contains(&a.container) && a.container != tree.id {
            annexes.push(*a);
        } else {
            unknown.push(a.annex);
        }
    }
    let mut plots: Vec<PlotRec> = Vec::new();
    for p in &lock.plots {
        match file_parent.get(&p.id) {
            Some(&m) => plots.push(PlotRec {
                node: p.id,
                parent: m,
                col: p.col,
                row: p.row,
                bucket: Bucket(p.bucket),
            }),
            None => unknown.push(p.id),
        }
    }
    // Children sit in the container or in one of its annexes: the one whose
    // inner rectangle holds them. Annexes that end up holding nothing go.
    loop {
        let layout =
            Layout::new(lock.extent, recs.clone(), plots.clone()).with_annexes(annexes.clone());
        let mut layout = layout;
        let host = |layout: &Layout, owner: NodeId, r: Rect| -> Option<NodeId> {
            std::iter::once(owner)
                .chain(
                    layout
                        .annexes
                        .iter()
                        .filter(|a| a.container == owner)
                        .map(|a| a.annex),
                )
                .find(|&h| layout.container(h).is_some_and(|c| inner_of(c).contains(r)))
        };
        let mut used: BTreeSet<NodeId> = BTreeSet::new();
        let moves: Vec<(usize, NodeId)> = layout
            .containers
            .iter()
            .enumerate()
            .filter(|(_, c)| layout.annex(c.node).is_none())
            .filter_map(|(i, c)| {
                let p = c.parent?;
                host(&layout, p, c.rect).filter(|&h| h != p).map(|h| (i, h))
            })
            .collect();
        for (i, h) in moves {
            layout.containers[i].parent = Some(h);
        }
        let pmoves: Vec<(usize, NodeId)> = layout
            .plots
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let r = plot_rect(p.col, p.row, p.bucket);
                host(&layout, p.parent, r)
                    .filter(|&h| h != p.parent)
                    .map(|h| (i, h))
            })
            .collect();
        for (i, h) in pmoves {
            layout.plots[i].parent = h;
        }
        // Whatever the tree now puts under a parent that is missing from the
        // lock, or whose rectangle no longer holds it, is placed afresh.
        let mut pruned = false;
        loop {
            let bad: Vec<NodeId> = layout
                .containers
                .iter()
                .filter_map(|c| Some((c.node, c.parent?, c.rect)))
                .chain(
                    layout
                        .plots
                        .iter()
                        .map(|p| (p.node, p.parent, plot_rect(p.col, p.row, p.bucket))),
                )
                .filter(|&(_, p, r)| {
                    layout
                        .container(p)
                        .is_none_or(|pc| !inner_of(pc).contains(r))
                })
                .map(|(n, _, _)| n)
                .collect();
            if bad.is_empty() {
                break;
            }
            pruned = true;
            let gone: BTreeSet<NodeId> = bad.into_iter().collect();
            layout.containers.retain(|c| !gone.contains(&c.node));
            layout.plots.retain(|p| !gone.contains(&p.node));
            layout.annexes.retain(|a| {
                !gone.contains(&a.annex)
                    && layout
                        .containers
                        .binary_search_by_key(&a.container, |c| c.node)
                        .is_ok()
            });
        }
        if pruned {
            recs = layout
                .containers
                .iter()
                .filter(|c| layout.annex(c.node).is_none())
                .copied()
                .collect();
            plots = layout.plots.clone();
            annexes = layout.annexes.clone();
            continue;
        }
        for c in &layout.containers {
            used.extend(c.parent);
        }
        for p in &layout.plots {
            used.insert(p.parent);
        }
        let empty: Vec<NodeId> = layout
            .annexes
            .iter()
            .map(|a| a.annex)
            .filter(|a| !used.contains(a))
            .collect();
        if empty.is_empty() {
            return finish(layout, &cont, &file_parent, unknown);
        }
        annexes.retain(|a| !empty.contains(&a.annex));
        recs.retain(|c| !empty.contains(&c.node));
        unknown.extend(empty);
    }
}

fn finish(
    layout: Layout,
    cont: &BTreeMap<NodeId, (crate::ContainerKind, Option<NodeId>)>,
    file_parent: &BTreeMap<NodeId, NodeId>,
    mut unknown: Vec<NodeId>,
) -> Result<Reconciled, BuildError> {
    // Geometry: every child inside its parent's inner rectangle, no overlap.
    let mut occ: BTreeMap<NodeId, ContainerOcc> = layout
        .containers
        .iter()
        .map(|c| (c.node, ContainerOcc::new(inner_of(c))))
        .collect();
    for c in &layout.containers {
        if let Some(p) = c.parent {
            let o = occ.get_mut(&p).ok_or(BuildError::WrongParent(c.node))?;
            o.place(c.node, c.rect)?;
        }
    }
    for p in &layout.plots {
        let o = occ
            .get_mut(&p.parent)
            .ok_or(BuildError::WrongParent(p.node))?;
        o.place(p.node, plot_rect(p.col, p.row, p.bucket))?;
    }
    let mut missing: Vec<NodeId> = cont
        .keys()
        .filter(|id| layout.container(**id).is_none())
        .chain(file_parent.keys().filter(|id| layout.plot(**id).is_none()))
        .copied()
        .collect();
    missing.sort_unstable();
    unknown.sort_unstable();
    Ok(Reconciled {
        layout,
        missing,
        unknown,
    })
}
