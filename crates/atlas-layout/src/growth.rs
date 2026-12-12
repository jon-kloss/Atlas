//! SDD 4.3 rules 4 and 3 as decision 0030 words them, annexes in the
//! layout model, and the other candidate rules of spike #178.
//!
//! The rules in force by default:
//!
//! - Rule 4, [`Growth::Annex`]: a child that does not fit is placed by rule
//!   1 over every rectangle of its container (the container and its
//!   annexes), closest to its previous sibling. A container with no room
//!   first grows in place, south (and east when a child is wider), in any of
//!   its rectangles, starting with the one the child was looked for in.
//!   Otherwise it keeps its place and gains an annex: a second rectangle,
//!   placed by rule 1 in its parent as the next child after the container
//!   (anchored on the container's centre), with an inner side of the larger
//!   of what the child needs and the ceiling of the square root of a
//!   quarter of the container's inner area. A parent with no room for the
//!   annex follows the same rule; the city always grows. Nothing already
//!   placed ever moves.
//! - Rule 3, [`Rule3::Hold`]: a file that grows a bucket and cannot grow in
//!   place keeps its plot and its old bucket (it is held). It grows in place
//!   to its bucket as soon as a batch frees cells in its rectangle (a
//!   deletion, a move away, a shrink, or the rectangle growing) and the
//!   cells east and south of it are free, or at the next re-survey.
//!
//! An annex has an id of its own, `u64::MAX - n` for the smallest `n >= 1`
//! not taken when it is made, so the same layout gives the same id whether
//! or not it was reloaded. Its key in step 1 order is its container's with
//! its own id; it is never the anchor of rule 1. It is a container record of
//! its container's kind whose parent is the rectangle it lies in, listed in
//! [`crate::Layout::annexes`] with the container it belongs to; a file in it
//! has it as its parent. It goes when it is emptied, and its container is
//! kept while any annex holds something. A rename between a container and
//! its annex keeps the plot; a change never names an annex as a parent.
//!
//! The other candidates are selectable only so that the `replay_rules`
//! example and `docs/research/layout-stability.md` can be reproduced; the
//! product does not use them:
//!
//! - [`Growth::Sdd`]: rule 4 before decision 0030 (`crate::live_container`):
//!   the container moves within its parent at its new size.
//! - [`Growth::PushSouth`] (candidate A): the container grows south (and
//!   east if a child is wider) in place, keeping its north-west corner. Every
//!   sibling its new rectangle overlaps shifts south just enough to clear it,
//!   and so on down the parent; the parent grows the same way if the shifted
//!   children no longer fit, up to the city, which grows south and east.
//! - [`Growth::ParentFirst`] (candidate B): when the container cannot grow
//!   in place, the parent grows first if the new rectangle runs past the
//!   parent's edge; then the cheaper of two moves is made, counted in plots
//!   carried: move the container by rule 1 at its new size, or move the
//!   siblings that block the new rectangle by rule 1 and grow in place. Ties
//!   move the container. If the parent has no room for the move, it grows by
//!   the same rule and the choice is made again.
//! - [`Growth::Hybrid`] (candidate E): as the annex rule, but before making
//!   an annex it tries the moves of candidate B without growing the parent,
//!   and makes one when it carries at most `per_mille` thousandths of the
//!   plots (at least one plot).
//! - [`Rule3::Sdd`]: rule 3 before decision 0030, the file moves by rule 1;
//!   [`Rule3::Nudge`]: it first takes the nearest larger square covering its
//!   old plot.
//!
//! All choices are integer arithmetic with total orders, so every rule is
//! deterministic.

use std::collections::BTreeSet;

use atlas_core::NodeId;

use crate::grid::{Bucket, Rect};
use crate::live::{ChangeError, Cont, ContainerOcc, Key, Kid, LiveLayout, plot_rect};
use crate::live_container::{Rep, Search, nearest_rect};
use crate::model::{ContainerRec, PlotRec};
use crate::survey::SurveyRules;

/// Which rule makes room in a full container. See the module documentation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Growth {
    /// SDD 4.3 rule 4 before decision 0030: the container moves.
    Sdd,
    /// Candidate A: grow in place, push southern siblings south.
    PushSouth,
    /// Candidate B: grow the parent first, move the cheaper of the container
    /// and its blockers.
    ParentFirst,
    /// SDD 4.3 rule 4 (decision 0030): grow in place or add an annex;
    /// nothing moves. The default.
    #[default]
    Annex,
    /// Candidate E: a B move when it carries at most `per_mille` thousandths
    /// of the plots, otherwise an annex.
    Hybrid { per_mille: u32 },
}

/// What a file that grows a bucket does when it cannot grow in place
/// (spike #178). Bucket changes that shrink, or that fit in place, are SDD
/// rule 3 under every variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rule3 {
    /// SDD 4.3 rule 3 before decision 0030: it moves by rule 1.
    Sdd,
    /// It first takes the nearest larger square that covers its old plot
    /// (its north-west corner moves west or north by at most the growth),
    /// then rule 1.
    Nudge,
    /// SDD 4.3 rule 3 (decision 0030): it keeps its plot and its old
    /// bucket; its footprint lags its size until it can grow in place or the
    /// next re-survey. The default.
    #[default]
    Hold,
}

impl Rule3 {
    /// `sdd`, `nudge` or `hold`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Rule3::Sdd => "sdd",
            Rule3::Nudge => "nudge",
            Rule3::Hold => "hold",
        }
    }

    /// The variant named by [`Rule3::name`].
    #[must_use]
    pub fn parse(s: &str) -> Option<Rule3> {
        match s {
            "sdd" => Some(Rule3::Sdd),
            "nudge" => Some(Rule3::Nudge),
            "hold" => Some(Rule3::Hold),
            _ => None,
        }
    }
}

impl Growth {
    /// A short name: `sdd`, `push`, `parent`, `annex`, `hybrid:N`.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            Growth::Sdd => "sdd".into(),
            Growth::PushSouth => "push".into(),
            Growth::ParentFirst => "parent".into(),
            Growth::Annex => "annex".into(),
            Growth::Hybrid { per_mille } => format!("hybrid:{per_mille}"),
        }
    }

    /// The rule named by [`Growth::name`].
    #[must_use]
    pub fn parse(s: &str) -> Option<Growth> {
        Some(match s {
            "sdd" => Growth::Sdd,
            "push" => Growth::PushSouth,
            "parent" => Growth::ParentFirst,
            "annex" => Growth::Annex,
            _ => Growth::Hybrid {
                per_mille: s.strip_prefix("hybrid:")?.parse().ok()?,
            },
        })
    }
}

impl LiveLayout {
    /// Chooses the container-growth rule for later changes.
    pub fn set_growth(&mut self, g: Growth) {
        self.growth = g;
    }

    /// The container-growth rule in force.
    #[must_use]
    pub fn growth(&self) -> Growth {
        self.growth
    }

    /// The survey rules that size containers added later (default: the
    /// first survey's).
    pub fn set_new_container_rules(&mut self, rules: SurveyRules) {
        self.new_rules = rules;
    }

    /// Chooses the rule 3 variant for later changes (default
    /// [`Rule3::Sdd`]).
    pub fn set_rule3(&mut self, r: Rule3) {
        self.rule3 = r;
    }

    /// The nudge position for plot `p` growing to bucket `nb` in container
    /// `cid`, whose occupancy no longer holds `p`.
    pub(crate) fn nudge_pos(&self, cid: NodeId, p: &PlotRec, nb: Bucket) -> Option<(u32, u32)> {
        if self.rule3 != Rule3::Nudge || nb.side() <= p.bucket.side() {
            return None;
        }
        let d = nb.side() - p.bucket.side();
        let mut offsets: Vec<(u32, u32)> = (0..=d)
            .flat_map(|dx| (0..=d).map(move |dy| (dx, dy)))
            .filter(|&(dx, dy)| dx + dy > 0 && dx <= p.col && dy <= p.row)
            .collect();
        offsets.sort_unstable_by_key(|&(dx, dy)| (dx + dy, dy, dx));
        let occ = &self.conts[&cid].occ;
        offsets
            .into_iter()
            .map(|(dx, dy)| (p.col - dx, p.row - dy))
            .find(|&(col, row)| occ.fits(plot_rect(col, row, nb)))
    }

    /// Annexes made since this live layout was built, and annexes that
    /// hold something now.
    #[must_use]
    pub fn annexes(&self) -> (u64, usize) {
        (self.annex_count, self.annex_of.len())
    }

    /// The annexes of container `c`, in id order (empty for none).
    #[must_use]
    pub fn annexes_of(&self, c: NodeId) -> &[NodeId] {
        self.annexes.get(&c).map_or(&[], Vec::as_slice)
    }

    /// Counts for the re-survey offer (SDD 4.3, story #92): annexes per
    /// container and their share of container area.
    #[must_use]
    pub fn annex_report(&self) -> AnnexReport {
        let area = |id: NodeId| self.conts[&id].rec.rect.area();
        let per_container: Vec<ContainerAnnexes> = self
            .annexes
            .iter()
            .map(|(&container, list)| ContainerAnnexes {
                container,
                annexes: list.len(),
                annex_area: list.iter().map(|&a| area(a)).sum(),
                area: area(container),
            })
            .collect();
        AnnexReport {
            annex_area: per_container.iter().map(|c| c.annex_area).sum(),
            container_area: self
                .conts
                .keys()
                .filter(|&&id| id != self.root)
                .map(|&id| area(id))
                .sum(),
            per_container,
        }
    }

    /// Files drawn smaller than their size says (rule 3 hold): their bucket
    /// is below the one their last measure gives.
    #[must_use]
    pub fn held_count(&self) -> usize {
        self.held.values().map(BTreeSet::len).sum()
    }

    /// Is this file's footprint held below its size?
    #[must_use]
    pub fn is_held(&self, id: NodeId) -> bool {
        self.plots
            .get(&id)
            .is_some_and(|p| self.held.get(&p.parent).is_some_and(|h| h.contains(&id)))
    }

    /// The tree container that rectangle `c` belongs to: itself, or the
    /// container an annex extends.
    #[must_use]
    pub fn owner(&self, c: NodeId) -> NodeId {
        self.annex_of.get(&c).copied().unwrap_or(c)
    }

    /// The rectangles of `c`'s container: `c` first, then the container,
    /// then its annexes in id order.
    fn group(&self, c: NodeId) -> Vec<NodeId> {
        let o = self.owner(c);
        let mut g = vec![c];
        if o != c {
            g.push(o);
        }
        if let Some(list) = self.annexes.get(&o) {
            g.extend(list.iter().copied().filter(|&a| a != c));
        }
        g
    }

    /// Rule 1's anchor in a container with annexes: the doubled centre of
    /// the child just before `key` in any rectangle of `cid`'s container,
    /// skipping `skip` and annexes (an annex is part of its container, never
    /// a sibling to anchor on); the doubled north-west inner corner of the
    /// container if none.
    fn group_anchor(&self, cid: NodeId, key: &Key, skip: Option<NodeId>) -> (i64, i64) {
        let mut best: Option<(&Key, Rect)> = None;
        for g in self.group(cid) {
            let kids = &self.conts[&g].kids;
            let end = kids.partition_point(|k| k.key < *key);
            if let Some(k) = kids[..end]
                .iter()
                .rev()
                .find(|k| Some(k.key.4) != skip && !self.annex_of.contains_key(&k.key.4))
                && best.is_none_or(|(b, _)| k.key > *b)
            {
                best = Some((&k.key, self.kid_rect(k)));
            }
        }
        match best {
            Some((_, r)) => centre(r),
            None => {
                let inner = self.conts[&self.owner(cid)].occ.inner;
                (2 * i64::from(inner.col), 2 * i64::from(inner.row))
            }
        }
    }

    /// Rule 1 over every rectangle of `cid`'s container: the free position
    /// closest to `anchor`, ties north, then west, then `cid` first and
    /// annexes in id order.
    fn search_group(
        &self,
        cid: NodeId,
        size: (u32, u32),
        anchor: (i64, i64),
        skip: Option<NodeId>,
        search: Search,
    ) -> Option<(NodeId, (u32, u32))> {
        let (w, h) = (i64::from(size.0), i64::from(size.1));
        let mut best: Option<((i128, u32, u32), NodeId)> = None;
        for g in self.group(cid) {
            let Some((col, row)) = self.search_from(g, size, anchor, skip, search) else {
                continue;
            };
            let dx = i128::from(2 * i64::from(col) + w - anchor.0);
            let dy = i128::from(2 * i64::from(row) + h - anchor.1);
            let rank = (dx * dx + dy * dy, row, col);
            if best.is_none_or(|(b, _)| rank < b) {
                best = Some((rank, g));
            }
        }
        best.map(|((_, row, col), g)| (g, (col, row)))
    }

    /// Rule 1 and, with `grow`, a candidate rule for a full container.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn find_pos_candidate(
        &mut self,
        cid: NodeId,
        size: (u32, u32),
        key: &Key,
        skip: Option<NodeId>,
        search: Search,
        grow: bool,
        rep: &mut Rep,
    ) -> Result<(NodeId, (u32, u32)), ChangeError> {
        self.find_pos_at(cid, size, At::Key(key), skip, search, grow, rep)
    }

    /// As [`LiveLayout::find_pos_candidate`], anchored on a child's key or
    /// on a fixed point.
    #[allow(clippy::too_many_arguments)]
    fn find_pos_at(
        &mut self,
        cid: NodeId,
        size: (u32, u32),
        at: At<'_>,
        skip: Option<NodeId>,
        search: Search,
        grow: bool,
        rep: &mut Rep,
    ) -> Result<(NodeId, (u32, u32)), ChangeError> {
        let anchor = |l: &LiveLayout| match at {
            At::Key(k) => l.group_anchor(cid, k, skip),
            At::Point(p) => p,
        };
        if let Some(found) = self.search_group(cid, size, anchor(self), skip, search) {
            return Ok(found);
        }
        if !grow {
            return Err(ChangeError::NoRoom { container: cid });
        }
        if cid == self.root {
            self.grow_city(size, skip, rep);
        } else {
            match self.growth {
                Growth::Sdd => unreachable!("rule 4 before decision 0030 is not here"),
                Growth::PushSouth => {
                    let s = self.grown_size(cid, size, skip);
                    self.push_grow(cid, s, rep);
                }
                Growth::ParentFirst => {
                    let s = self.grown_size(cid, size, skip);
                    self.b_grow(cid, s, rep);
                }
                Growth::Annex => self.annex_room(cid, size, skip, None, rep),
                Growth::Hybrid { per_mille } => {
                    self.annex_room(cid, size, skip, Some(per_mille), rep);
                }
            }
        }
        // Only the rectangle that grew, or the new annex, has room; a
        // candidate that moves things may have moved the anchor.
        Ok(self
            .search_group(cid, size, anchor(self), skip, search)
            .expect("the rule made room"))
    }

    /// Outer size of container `c` for an inner rectangle of `w` by `h`.
    fn outer(&self, c: NodeId, w: u32, h: u32) -> (u32, u32) {
        if c == self.root {
            (w, h)
        } else {
            (w + 2, h + 2)
        }
    }

    /// The city grows to at least `size`, south and east.
    fn grow_root_to(&mut self, size: (u32, u32), rep: &mut Rep) {
        let root = self.root;
        let inner = self.conts[&root].occ.inner;
        let n = Rect {
            w: inner.w.max(size.0),
            h: inner.h.max(size.1),
            ..inner
        };
        if n == inner {
            return;
        }
        let cont = self.conts.get_mut(&root).expect("the city exists");
        cont.rec.rect = n;
        cont.occ.reshape(n);
        self.extent = (
            self.extent.0.max(n.col + n.w),
            self.extent.1.max(n.row + n.h),
        );
        rep.city_grew = true;
        rep.freed.insert(root);
    }

    /// Files placed anywhere inside `k` (1 for a file).
    fn plots_under(&self, k: &Kid) -> u64 {
        if k.file {
            return 1;
        }
        let mut n = 0;
        let mut stack = vec![k.key.4];
        while let Some(id) = stack.pop() {
            for kid in &self.conts[&id].kids {
                if kid.file {
                    n += 1;
                } else {
                    stack.push(kid.key.4);
                }
            }
        }
        n
    }

    /// Shifts child `k` of `parent` by (`dx`, `dy`) with everything in it.
    /// The parent's occupancy is the caller's job.
    fn shift_kid(&mut self, k: &Kid, dx: u32, dy: u32, rep: &mut Rep) {
        let id = k.key.4;
        if k.file {
            let p = self.plots.get_mut(&id).expect("plot exists");
            rep.touch(id, Some((p.col, p.row, p.bucket)));
            p.col += dx;
            p.row += dy;
            return;
        }
        rep.relocated.insert(id);
        let mut stack = vec![id];
        while let Some(c) = stack.pop() {
            let cont = self.conts.get_mut(&c).expect("container exists");
            cont.rec.rect.col += dx;
            cont.rec.rect.row += dy;
            cont.occ.inner.col += dx;
            cont.occ.inner.row += dy;
            let kids: Vec<(NodeId, bool)> = cont.kids.iter().map(|k| (k.key.4, k.file)).collect();
            for (kid, file) in kids {
                if file {
                    let p = self.plots.get_mut(&kid).expect("plot exists");
                    rep.touch(kid, Some((p.col, p.row, p.bucket)));
                    p.col += dx;
                    p.row += dy;
                } else {
                    stack.push(kid);
                }
            }
        }
    }

    /// Moves child `k` of `parent` to `pos`, same size; the place must be
    /// free.
    fn move_kid(&mut self, parent: NodeId, k: &Kid, pos: (u32, u32), rep: &mut Rep) {
        let old = self.kid_rect(k);
        if k.file {
            let id = k.key.4;
            let pocc = self.occ_mut(parent);
            pocc.set(old, false);
            pocc.set(
                Rect {
                    col: pos.0,
                    row: pos.1,
                    ..old
                },
                true,
            );
            let p = self.plots.get_mut(&id).expect("plot exists");
            rep.touch(id, Some((p.col, p.row, p.bucket)));
            p.col = pos.0;
            p.row = pos.1;
        } else {
            self.relocate(k.key.4, pos, (old.w, old.h), rep);
        }
    }

    /// Candidate A: `c` takes outer size `size` in place; overlapped
    /// siblings shift south, and the parent grows the same way when they no
    /// longer fit.
    fn push_grow(&mut self, c: NodeId, size: (u32, u32), rep: &mut Rep) {
        if c == self.root {
            self.grow_root_to(size, rep);
            return;
        }
        let parent = self.conts[&c].rec.parent.expect("not the city");
        let r = self.conts[&c].rec.rect;
        let n = Rect {
            w: size.0.max(r.w),
            h: size.1.max(r.h),
            ..r
        };
        let kids: Vec<Kid> = self.conts[&parent]
            .kids
            .iter()
            .filter(|k| k.key.4 != c)
            .cloned()
            .collect();
        let old: Vec<Rect> = kids.iter().map(|k| self.kid_rect(k)).collect();
        let mut cur = old.clone();
        // Every shifted rectangle lies below `n`, so `n` itself is never
        // overlapped again; rows only grow, so this settles.
        let mut queue: Vec<Option<usize>> = vec![None];
        while let Some(q) = queue.pop() {
            let qr = q.map_or(n, |i| cur[i]);
            for (i, c) in cur.iter_mut().enumerate() {
                if Some(i) != q && c.overlaps(qr) {
                    c.row = qr.row + qr.h;
                    queue.push(Some(i));
                }
            }
        }
        let moved: Vec<usize> = (0..cur.len()).filter(|&i| cur[i] != old[i]).collect();
        let pin = self.conts[&parent].occ.inner;
        let ends = moved.iter().map(|&i| cur[i]).chain([n]);
        let right = ends.clone().map(|x| x.col + x.w).max().expect("n");
        let bottom = ends.map(|x| x.row + x.h).max().expect("n");
        if right > pin.col + pin.w || bottom > pin.row + pin.h {
            let w = (right - pin.col).max(pin.w);
            let h = (bottom - pin.row).max(pin.h);
            let s = self.outer(parent, w, h);
            self.push_grow(parent, s, rep);
        }
        let pocc = self.occ_mut(parent);
        pocc.set(r, false);
        for &i in &moved {
            pocc.set(old[i], false);
        }
        pocc.set(n, true);
        for &i in &moved {
            pocc.set(cur[i], true);
        }
        for &i in &moved {
            self.shift_kid(&kids[i], 0, cur[i].row - old[i].row, rep);
        }
        let cont = self.conts.get_mut(&c).expect("container exists");
        cont.rec.rect = n;
        cont.occ.reshape(n.inner());
        rep.grown.insert(c);
    }

    /// The siblings of `c` that a rectangle `n` overlaps.
    fn blockers(&self, parent: NodeId, c: NodeId, n: Rect) -> Vec<Kid> {
        self.conts[&parent]
            .kids
            .iter()
            .filter(|k| k.key.4 != c && self.kid_rect(k).overlaps(n))
            .cloned()
            .collect()
    }

    /// Moves every blocker by rule 1 in `parent`, clear of `n` and of each
    /// other, without growing the parent. All or nothing.
    fn move_blockers(&mut self, parent: NodeId, blockers: &[Kid], n: Rect, rep: &mut Rep) -> bool {
        let pin = self.conts[&parent].occ.inner;
        let mut obstacles = self.child_rects(parent, None);
        obstacles.push(n);
        let mut places = Vec::with_capacity(blockers.len());
        for b in blockers {
            let r = self.kid_rect(b);
            let anchor = self.anchor(parent, &b.key, Some(b.key.4));
            let Some(pos) = nearest_rect(pin, &obstacles, (r.w, r.h), anchor, None) else {
                return false;
            };
            obstacles.push(Rect {
                col: pos.0,
                row: pos.1,
                ..r
            });
            places.push(pos);
        }
        for (b, pos) in blockers.iter().zip(places) {
            self.move_kid(parent, b, pos, rep);
        }
        true
    }

    /// Candidate B: makes `c`'s outer size `size`.
    fn b_grow(&mut self, c: NodeId, size: (u32, u32), rep: &mut Rep) {
        if c == self.root {
            self.grow_root_to(size, rep);
            return;
        }
        loop {
            if self.grow_in_place(c, size, rep) {
                return;
            }
            let parent = self.conts[&c].rec.parent.expect("not the city");
            let r = self.conts[&c].rec.rect;
            let n = Rect {
                w: size.0,
                h: size.1,
                ..r
            };
            let pin = self.conts[&parent].occ.inner;
            if !pin.contains(n) {
                // Grow the parent first, so the container can grow in place.
                let w = (n.col + n.w - pin.col).max(pin.w);
                let h = (n.row + n.h - pin.row).max(pin.h);
                let s = self.outer(parent, w, h);
                self.b_grow(parent, s, rep);
                continue;
            }
            let blockers = self.blockers(parent, c, n);
            let cost_b: u64 = blockers.iter().map(|k| self.plots_under(k)).sum();
            let me = Kid {
                key: self.conts[&c].key.clone(),
                file: false,
            };
            let cost_c = self.plots_under(&me);
            if cost_b < cost_c {
                if self.move_blockers(parent, &blockers, n, rep) {
                    let grew = self.grow_in_place(c, size, rep);
                    debug_assert!(grew);
                    return;
                }
                let tall = blockers
                    .iter()
                    .map(|k| self.kid_rect(k).h)
                    .max()
                    .unwrap_or(1);
                let s = self.outer(parent, pin.w, pin.h + tall);
                self.b_grow(parent, s, rep);
                continue;
            }
            if let Some(pos) = self.search_move(c, parent, size) {
                self.relocate(c, pos, size, rep);
                return;
            }
            if parent == self.root {
                self.grow_city(size, None, rep);
            } else {
                let s = self.grown_size(parent, size, None);
                self.b_grow(parent, s, rep);
            }
        }
    }

    /// Candidate E's cheap move: the cheaper of moving `c`'s blockers or
    /// `c` itself, when it carries at most `cap` plots and fits without
    /// growing the parent.
    fn cheap_move(
        &mut self,
        c: NodeId,
        need: (u32, u32),
        skip: Option<NodeId>,
        cap: u64,
        rep: &mut Rep,
    ) -> bool {
        let size = self.grown_size(c, need, skip);
        let parent = self.conts[&c].rec.parent.expect("not the city");
        let r = self.conts[&c].rec.rect;
        let n = Rect {
            w: size.0,
            h: size.1,
            ..r
        };
        let me = Kid {
            key: self.conts[&c].key.clone(),
            file: false,
        };
        let cost_c = self.plots_under(&me);
        if self.conts[&parent].occ.inner.contains(n) {
            let blockers = self.blockers(parent, c, n);
            let cost_b: u64 = blockers.iter().map(|k| self.plots_under(k)).sum();
            if cost_b <= cap && cost_b < cost_c && self.move_blockers(parent, &blockers, n, rep) {
                let grew = self.grow_in_place(c, size, rep);
                debug_assert!(grew);
                return true;
            }
        }
        if cost_c <= cap
            && let Some(pos) = self.search_move(c, parent, size)
        {
            self.relocate(c, pos, size, rep);
            return true;
        }
        false
    }

    /// Rule 4 (candidate C) and candidate E: grows a rectangle of `cid`'s
    /// container in place, or (E) makes a cheap move, or adds an annex.
    fn annex_room(
        &mut self,
        cid: NodeId,
        need: (u32, u32),
        skip: Option<NodeId>,
        per_mille: Option<u32>,
        rep: &mut Rep,
    ) {
        for g in self.group(cid) {
            let s = self.grown_size(g, need, skip);
            if self.grow_in_place(g, s, rep) {
                return;
            }
        }
        if let Some(pm) = per_mille {
            let cap = (self.plots.len() as u64 * u64::from(pm) / 1000).max(1);
            if self.cheap_move(cid, need, skip, cap, rep) {
                return;
            }
        }
        self.add_annex(self.owner(cid), need, rep);
    }

    /// Adds an annex to `owner` with room for a child of `need`: inner
    /// sides the larger of `need` and the ceiling of the square root of a
    /// quarter of the container's inner area, placed by rule 1 in the
    /// container's parent as the next child after the container (anchored on
    /// the container's centre). A parent with no room makes room by the same
    /// rule; the annex then lies in the parent's annex or grown rectangle.
    fn add_annex(&mut self, owner: NodeId, need: (u32, u32), rep: &mut Rep) -> NodeId {
        let parent = self.conts[&owner].rec.parent.expect("not the city");
        let oi = self.conts[&owner].occ.inner;
        let side = ceil_sqrt((u64::from(oi.w) * u64::from(oi.h)).div_ceil(4));
        let size = (need.0.max(side) + 2, need.1.max(side) + 2);
        let at = At::Point(centre(self.conts[&owner].rec.rect));
        let (host, (col, row)) = self
            .find_pos_at(parent, size, at, None, Search::Rects, true, rep)
            .expect("the city can always grow");
        // After the parent made room, which may have added its own annex.
        let id = self.free_annex_id();
        self.annex_count += 1;
        let mut key = self.conts[&owner].key.clone();
        key.4 = id;
        let rect = Rect {
            col,
            row,
            w: size.0,
            h: size.1,
        };
        let rec = ContainerRec {
            node: id,
            kind: self.conts[&owner].rec.kind,
            parent: Some(host),
            rect,
        };
        self.conts.insert(
            id,
            Cont {
                rec,
                key: key.clone(),
                occ: ContainerOcc::new(rect.inner()),
                kids: Vec::new(),
            },
        );
        self.occ_mut(host).set(rect, true);
        self.insert_kid(host, key, false);
        self.annex_of.insert(id, owner);
        let list = self.annexes.entry(owner).or_default();
        let i = list.partition_point(|&a| a < id);
        list.insert(i, id);
        id
    }

    /// The id of a new annex: `u64::MAX - n` for the smallest `n >= 1` not
    /// taken by a container, an annex or a file. It depends only on the
    /// layout as it is, so a reloaded layout gives the same id.
    fn free_annex_id(&self) -> NodeId {
        (1..u64::MAX)
            .map(|n| NodeId(u64::MAX - n))
            .find(|id| !self.conts.contains_key(id) && !self.plots.contains_key(id))
            .expect("fewer than 2^64 nodes")
    }
}

/// Where rule 1 measures from.
#[derive(Clone, Copy)]
enum At<'a> {
    /// The child just before this key.
    Key(&'a Key),
    /// A doubled point.
    Point((i64, i64)),
}

/// Doubled centre of a rectangle.
fn centre(r: Rect) -> (i64, i64) {
    (
        2 * i64::from(r.col) + i64::from(r.w),
        2 * i64::from(r.row) + i64::from(r.h),
    )
}

/// What a re-survey offer reads about annexes (SDD 4.3, story #92).
/// Areas are outer rectangles in cells, borders included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnnexReport {
    /// Every container with at least one annex, by node id.
    pub per_container: Vec<ContainerAnnexes>,
    /// Area of every annex.
    pub annex_area: u64,
    /// Area of every container rectangle except the city, annexes
    /// included. Nested containers count at every level, in both sums.
    pub container_area: u64,
}

/// One container's annexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerAnnexes {
    pub container: NodeId,
    pub annexes: usize,
    /// Area of its annexes.
    pub annex_area: u64,
    /// Area of the container itself.
    pub area: u64,
}

impl AnnexReport {
    /// Containers with more than one annex.
    #[must_use]
    pub fn containers_over_one(&self) -> usize {
        self.per_container.iter().filter(|c| c.annexes > 1).count()
    }
}

/// The smallest `s` with `s * s >= v`, as a `u32` (at least 1).
fn ceil_sqrt(v: u64) -> u32 {
    let mut s = (v as f64).sqrt() as u64;
    while s * s < v {
        s += 1;
    }
    while s > 0 && (s - 1) * (s - 1) >= v {
        s -= 1;
    }
    u32::try_from(s.max(1)).expect("a container side fits in u32")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::grid::Bucket;
    use crate::history::{HistoryParams, synthetic_history};
    use crate::live::{Change, Moved};
    use crate::model::{ContainerIn, ContainerKind, FileIn, Layout, Measure, Role};
    use crate::replay::Replay;
    use crate::survey::survey;

    const CITY: u64 = 1;
    const DIST: u64 = 2;
    const M1: u64 = 3;
    const M2: u64 = 4;
    const M3: u64 = 5;

    fn rect(col: u32, row: u32, w: u32, h: u32) -> Rect {
        Rect { col, row, w, h }
    }

    fn file(id: u64, path: &str) -> FileIn {
        FileIn {
            id: NodeId(id),
            measure: Measure::Lines(10),
            first_commit: id as i64,
            path: path.as_bytes().to_vec(),
        }
    }

    fn cont(id: u64, kind: ContainerKind, t: i64, path: &str) -> ContainerIn {
        ContainerIn {
            id: NodeId(id),
            kind,
            role: Role::Library,
            pinned_order: None,
            first_commit: t,
            path: path.as_bytes().to_vec(),
            children: Vec::new(),
            files: Vec::new(),
        }
    }

    /// A 20 x 10 city, one district filling it (inner 18 x 8 at (1, 1)).
    /// M1 at (1, 1), 4 x 4, full: files 10 to 13. M2 east of it at (5, 1),
    /// one file 20. M3 south of M1 at (1, 5), `m3_files` files from 30 on.
    fn hand(m3_files: u64) -> LiveLayout {
        let mut m1 = cont(M1, ContainerKind::Module, 1, "d/m1");
        let mut m2 = cont(M2, ContainerKind::Module, 2, "d/m2");
        let mut m3 = cont(M3, ContainerKind::Module, 3, "d/m3");
        let mut plots = Vec::new();
        let plot = |node: u64, parent: u64, col, row| PlotRec {
            node: NodeId(node),
            parent: NodeId(parent),
            col,
            row,
            bucket: Bucket(0),
        };
        for (i, id) in (10..14).enumerate() {
            m1.files.push(file(id, &format!("d/m1/f{id}")));
            plots.push(plot(id, M1, 2 + i as u32 % 2, 2 + i as u32 / 2));
        }
        m2.files.push(file(20, "d/m2/f20"));
        plots.push(plot(20, M2, 6, 2));
        for (i, id) in (30..30 + m3_files).enumerate() {
            m3.files.push(file(id, &format!("d/m3/f{id}")));
            plots.push(plot(id, M3, 2 + i as u32 % 2, 6 + i as u32 / 2));
        }
        let mut d = cont(DIST, ContainerKind::District, 1, "d");
        d.children = vec![m1, m2, m3];
        let mut city = cont(CITY, ContainerKind::City, 0, "");
        city.children = vec![d];
        let rec = |node: u64, kind, parent: Option<u64>, rect| ContainerRec {
            node: NodeId(node),
            kind,
            parent: parent.map(NodeId),
            rect,
        };
        let layout = Layout::new(
            (20, 10),
            vec![
                rec(CITY, ContainerKind::City, None, rect(0, 0, 20, 10)),
                rec(
                    DIST,
                    ContainerKind::District,
                    Some(CITY),
                    rect(0, 0, 20, 10),
                ),
                rec(M1, ContainerKind::Module, Some(DIST), rect(1, 1, 4, 4)),
                rec(M2, ContainerKind::Module, Some(DIST), rect(5, 1, 4, 4)),
                rec(M3, ContainerKind::Module, Some(DIST), rect(1, 5, 4, 4)),
            ],
            plots,
        );
        LiveLayout::from_layout(layout, &city).expect("a valid hand layout")
    }

    fn add_to_m1(l: &mut LiveLayout) -> Vec<Moved> {
        let r = l
            .apply(&[Change::Add(file(14, "d/m1/f14"), NodeId(M1))])
            .expect("valid");
        assert!(l.occupancy_matches());
        r.moved
    }

    /// Files whose column or row changed (not new, not removed).
    fn moved(m: &[Moved]) -> Vec<u64> {
        m.iter()
            .filter(|m| matches!((m.from, m.to), (Some(a), Some(b)) if (a.0, a.1) != (b.0, b.1)))
            .map(|m| m.node.0)
            .collect()
    }

    fn rect_of(l: &LiveLayout, id: u64) -> Rect {
        l.container(NodeId(id)).expect("container").rect
    }

    #[test]
    fn names_round_trip() {
        for g in [
            Growth::Sdd,
            Growth::PushSouth,
            Growth::ParentFirst,
            Growth::Annex,
            Growth::Hybrid { per_mille: 3 },
        ] {
            assert_eq!(Growth::parse(&g.name()), Some(g));
        }
        for r in [Rule3::Sdd, Rule3::Nudge, Rule3::Hold] {
            assert_eq!(Rule3::parse(r.name()), Some(r));
        }
        assert_eq!(Growth::parse("hybrid:x"), None);
        assert_eq!(Growth::parse("sideways"), None);
        assert_eq!(Rule3::parse("sideways"), None);
        assert_eq!(ceil_sqrt(0), 1);
        assert_eq!(ceil_sqrt(16), 4);
        assert_eq!(ceil_sqrt(17), 5);
    }

    #[test]
    fn the_default_is_annex_and_hold() {
        // Rewritten for decision 0030 (was the_default_is_the_sdd_rule).
        let l = hand(1);
        assert_eq!((l.growth(), l.rule3), (Growth::Annex, Rule3::Hold));
        assert_eq!(l.new_rules, SurveyRules::default());
    }

    #[test]
    fn with_default_rules_is_annex_and_hold() {
        // Rewritten for decision 0030 (was with_default_rules_is_the_sdd_
        // replay): `Replay::new` is `with_rules(.., Growth::Annex)`, and
        // nothing relocates.
        for seed in 1..=3 {
            let p = HistoryParams {
                seed,
                files: 1_500,
                commits: 300,
                files_per_module: 8,
                modules_per_district: 6,
            };
            let h = synthetic_history(&p);
            let mut a = Replay::new(&h.tree, 50).unwrap();
            let mut b =
                Replay::with_rules(&h.tree, 50, &SurveyRules::default(), Growth::Annex).unwrap();
            for c in &h.commits {
                assert_eq!(a.step(c), b.step(c));
            }
            assert_eq!(a.report(), b.report());
            assert_eq!(a.live().layout(), b.live().layout());
            assert_eq!(a.report().relocated, 0);
            assert!(a.live().annexes().0 > 0, "the history fills some module");
        }
    }

    #[test]
    fn research_sdd_rule_relocates_in_replay() {
        let p = HistoryParams {
            seed: 1,
            files: 1_500,
            commits: 300,
            files_per_module: 8,
            modules_per_district: 6,
        };
        let h = synthetic_history(&p);
        let mut b = Replay::with_rules(&h.tree, 50, &SurveyRules::default(), Growth::Sdd).unwrap();
        for c in &h.commits {
            b.step(c).unwrap();
        }
        assert!(b.report().relocated > 0, "rule 4 relocates in this history");
    }

    #[test]
    fn sdd_relocates_the_full_module() {
        let mut l = hand(4);
        l.set_growth(Growth::Sdd);
        let m = add_to_m1(&mut l);
        assert_eq!(moved(&m), vec![10, 11, 12, 13]);
        assert_ne!(rect_of(&l, M1).col, 1);
    }

    #[test]
    fn push_south_grows_in_place_and_shifts_the_module_below() {
        let mut l = hand(4);
        l.set_growth(Growth::PushSouth);
        let m = add_to_m1(&mut l);
        // M1 grows one row; M3 shifts one row south; the district and the
        // city grow one row to hold it; M2 stays.
        assert_eq!(rect_of(&l, M1), rect(1, 1, 4, 5));
        assert_eq!(rect_of(&l, M3), rect(1, 6, 4, 4));
        assert_eq!(rect_of(&l, M2), rect(5, 1, 4, 4));
        assert_eq!(rect_of(&l, DIST), rect(0, 0, 20, 11));
        assert_eq!(l.extent(), (20, 11));
        assert_eq!(moved(&m), vec![30, 31, 32, 33]);
        assert_eq!(l.plot(NodeId(14)).map(|p| p.parent), Some(NodeId(M1)));
    }

    #[test]
    fn parent_first_moves_the_cheaper_blocker() {
        let mut l = hand(1);
        l.set_growth(Growth::ParentFirst);
        let m = add_to_m1(&mut l);
        // M3 holds one file and M1 four: M3 moves, M1 grows in place.
        assert_eq!(rect_of(&l, M1), rect(1, 1, 4, 5));
        assert_ne!(rect_of(&l, M3), rect(1, 5, 4, 4));
        assert_eq!(moved(&m), vec![30]);
    }

    #[test]
    fn parent_first_moves_the_container_when_it_is_cheaper() {
        let mut l = hand(4);
        l.set_growth(Growth::ParentFirst);
        // Ties move the container, as rule 4 does.
        let m = add_to_m1(&mut l);
        assert_eq!(moved(&m), vec![10, 11, 12, 13]);
        assert_eq!(rect_of(&l, M3), rect(1, 5, 4, 4));
    }

    #[test]
    fn annex_moves_nothing() {
        let mut l = hand(4);
        let before = l.layout();
        l.set_growth(Growth::Annex);
        let m = add_to_m1(&mut l);
        assert!(moved(&m).is_empty());
        for c in &before.containers {
            assert_eq!(l.container(c.node).map(|r| r.rect), Some(c.rect));
        }
        let p = *l.plot(NodeId(14)).expect("placed");
        assert_eq!(l.annexes(), (1, 1));
        let annex = l.container(p.parent).expect("the annex");
        assert_eq!(annex.parent, Some(NodeId(DIST)));
        assert_eq!(l.owner(p.parent), NodeId(M1));
        // Inner side: the larger of 1 and ceil(sqrt(4 / 4)) = 1.
        assert_eq!((annex.rect.w, annex.rect.h), (3, 3));

        // A rename between the module and its annex keeps the plot.
        let r = l
            .apply(&[Change::Rename {
                id: NodeId(14),
                new_path: b"d/m1/g14".to_vec(),
                new_parent: NodeId(M1),
            }])
            .unwrap();
        assert!(r.moved.is_empty());
        // Emptying the annex removes it, and only it.
        let r = l.apply(&[Change::Remove(NodeId(14))]).unwrap();
        assert!(r.removed.is_empty());
        assert_eq!(l.annexes(), (1, 0));
        assert!(l.container(p.parent).is_none());
        assert!(l.occupancy_matches());
        // Emptying the module goes as before.
        let all: Vec<Change> = (10..14).map(|i| Change::Remove(NodeId(i))).collect();
        let r = l.apply(&all).unwrap();
        assert_eq!(r.removed, vec![NodeId(M1)]);
    }

    #[test]
    fn a_module_with_an_annex_stays_while_the_annex_holds_files() {
        let mut l = hand(4);
        l.set_growth(Growth::Annex);
        add_to_m1(&mut l);
        let all: Vec<Change> = (10..14).map(|i| Change::Remove(NodeId(i))).collect();
        let r = l.apply(&all).unwrap();
        assert!(r.removed.is_empty());
        assert!(l.container(NodeId(M1)).is_some());
        let r = l.apply(&[Change::Remove(NodeId(14))]).unwrap();
        assert_eq!(r.removed, vec![NodeId(M1)]);
        assert_eq!(l.annexes(), (1, 0));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn an_annex_emptied_by_a_measure_change_goes() {
        let mut l = hand(4);
        // Only the research rule 3 moves a file that grows.
        l.set_rule3(Rule3::Sdd);
        add_to_m1(&mut l);
        let all: Vec<Change> = (10..14).map(|i| Change::Remove(NodeId(i))).collect();
        l.apply(&all).unwrap();
        // 14 grows to 2 x 2: it no longer fits its 1 x 1 annex and moves
        // back into the emptied module, which empties the annex.
        l.apply(&[Change::Measure(NodeId(14), Measure::Lines(40))])
            .unwrap();
        assert_eq!(l.plot(NodeId(14)).map(|p| p.parent), Some(NodeId(M1)));
        assert_eq!(l.annexes(), (1, 0));
        let r = l.apply(&[Change::Remove(NodeId(14))]).unwrap();
        assert_eq!(r.removed, vec![NodeId(M1)]);
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_held_file_keeps_its_annex() {
        // The default rules: 14 cannot grow in its 1 x 1 annex, so it is
        // held there and the annex stays.
        let mut l = hand(4);
        add_to_m1(&mut l);
        let a = l.plot(NodeId(14)).unwrap().parent;
        let all: Vec<Change> = (10..14).map(|i| Change::Remove(NodeId(i))).collect();
        l.apply(&all).unwrap();
        let r = l
            .apply(&[Change::Measure(NodeId(14), Measure::Lines(40))])
            .unwrap();
        assert!(r.moved.is_empty());
        assert_eq!(l.plot(NodeId(14)).map(|p| p.parent), Some(a));
        assert!(l.is_held(NodeId(14)));
        assert_eq!(l.annexes(), (1, 1));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn hybrid_moves_only_within_its_cap() {
        let mut l = hand(1);
        l.set_growth(Growth::Hybrid { per_mille: 0 });
        // The cap is at least one plot: M3 (one file) moves.
        let m = add_to_m1(&mut l);
        assert_eq!(moved(&m), vec![30]);
        assert_eq!(l.annexes(), (0, 0));

        let mut l = hand(2);
        l.set_growth(Growth::Hybrid { per_mille: 0 });
        let m = add_to_m1(&mut l);
        assert!(moved(&m).is_empty());
        assert_eq!(l.annexes(), (1, 1));
    }

    #[test]
    fn hold_keeps_the_plot_and_the_bucket() {
        let mut l = hand(4);
        l.set_rule3(Rule3::Hold);
        // File 10 at (2, 2) cannot grow to 2 x 2: 11 is east of it.
        let r = l
            .apply(&[Change::Measure(NodeId(10), Measure::Lines(40))])
            .unwrap();
        assert!(r.moved.is_empty());
        assert_eq!(l.plot(NodeId(10)).map(|p| p.bucket), Some(Bucket(0)));
        // Shrinking is SDD rule 3.
        let r = l
            .apply(&[Change::Measure(NodeId(10), Measure::Lines(1))])
            .unwrap();
        assert!(r.moved.is_empty());
        assert!(l.occupancy_matches());
    }

    #[test]
    fn nudge_takes_a_covering_square() {
        let mut l = hand(1);
        l.set_rule3(Rule3::Nudge);
        // M3 holds one file at (2, 6); the cells east, south and south-east
        // are free, so 30 grows in place. File 13 at (3, 3) in full M1 has
        // no covering square free.
        let r = l
            .apply(&[Change::Measure(NodeId(30), Measure::Lines(40))])
            .unwrap();
        assert!(moved(&r.moved).is_empty());
        assert_eq!(l.plot(NodeId(30)).map(|p| p.bucket), Some(Bucket(1)));
        // Block east of 30 with nothing else free but the north-west.
        let mut l = hand(4);
        l.set_rule3(Rule3::Nudge);
        l.apply(&[Change::Remove(NodeId(10))]).unwrap();
        l.apply(&[Change::Remove(NodeId(11))]).unwrap();
        l.apply(&[Change::Remove(NodeId(12))]).unwrap();
        // 13 at (3, 3) grows to 2 x 2: east and south are the border, so the
        // nearest covering square is at (2, 2).
        let r = l
            .apply(&[Change::Measure(NodeId(13), Measure::Lines(40))])
            .unwrap();
        assert_eq!(l.plot(NodeId(13)).map(|p| (p.col, p.row)), Some((2, 2)));
        assert_eq!(moved(&r.moved), vec![13]);
        assert!(l.occupancy_matches());
    }

    /// Layout invariants: every child inside its parent's inner rectangle,
    /// no two children of one parent overlap.
    fn check(l: &LiveLayout) {
        assert!(l.occupancy_matches());
        let lay = l.layout();
        let recs: BTreeMap<NodeId, ContainerRec> =
            lay.containers.iter().map(|c| (c.node, *c)).collect();
        let mut kids: BTreeMap<NodeId, Vec<Rect>> = BTreeMap::new();
        for c in &lay.containers {
            if let Some(p) = c.parent {
                kids.entry(p).or_default().push(c.rect);
            }
        }
        for p in &lay.plots {
            kids.entry(p.parent)
                .or_default()
                .push(crate::live::plot_rect(p.col, p.row, p.bucket));
        }
        // An empty annex is gone.
        for a in &lay.annexes {
            assert!(kids.contains_key(&a.annex), "empty annex {a:?}");
        }
        for (parent, rs) in kids {
            let inner = crate::live::inner_of(&recs[&parent]);
            for (i, a) in rs.iter().enumerate() {
                assert!(inner.contains(*a), "{parent:?}: {a:?} outside {inner:?}");
                for b in &rs[i + 1..] {
                    assert!(!a.overlaps(*b), "{parent:?}: {a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn a_held_file_moved_to_a_roomy_module_grows_there() {
        // Review of #187: a held file renamed into another module keeps its
        // bucket (rule 5) and then grows in place if its new place lets it.
        let mut l = hand(0);
        l.apply(&[Change::Measure(NodeId(10), Measure::Lines(40))])
            .unwrap();
        assert!(l.is_held(NodeId(10)));
        l.apply(&[Change::Rename {
            id: NodeId(10),
            new_path: b"d/m3/f10".to_vec(),
            new_parent: NodeId(M3),
        }])
        .unwrap();
        let p = *l.plot(NodeId(10)).unwrap();
        assert_eq!(
            (p.parent, p.col, p.row, p.bucket),
            (NodeId(M3), 2, 6, Bucket(1))
        );
        assert!(!l.is_held(NodeId(10)));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_removed_container_lets_a_held_file_grow() {
        // Review of #187: a district holds file 50 at (1, 1) and module M1
        // east of it at (2, 1). 50 grows a bucket and is held; deleting M1's
        // only file removes M1 at the end of the batch, and 50 grows then.
        let mut m = cont(M1, ContainerKind::Module, 2, "d/m1");
        m.files.push(file(60, "d/m1/f60"));
        let mut d = cont(DIST, ContainerKind::District, 1, "d");
        d.files.push(file(50, "d/f50"));
        d.children = vec![m];
        let mut city = cont(CITY, ContainerKind::City, 0, "");
        city.children = vec![d];
        let rec = |node: u64, kind, parent: Option<u64>, rect| ContainerRec {
            node: NodeId(node),
            kind,
            parent: parent.map(NodeId),
            rect,
        };
        let plot = |node: u64, parent: u64, col, row| PlotRec {
            node: NodeId(node),
            parent: NodeId(parent),
            col,
            row,
            bucket: Bucket(0),
        };
        let layout = Layout::new(
            (8, 8),
            vec![
                rec(CITY, ContainerKind::City, None, rect(0, 0, 8, 8)),
                rec(DIST, ContainerKind::District, Some(CITY), rect(0, 0, 8, 8)),
                rec(M1, ContainerKind::Module, Some(DIST), rect(2, 1, 3, 3)),
            ],
            vec![plot(50, DIST, 1, 1), plot(60, M1, 3, 2)],
        );
        let mut l = LiveLayout::from_layout(layout, &city).unwrap();
        l.apply(&[Change::Measure(NodeId(50), Measure::Lines(40))])
            .unwrap();
        assert!(l.is_held(NodeId(50)));
        let r = l.apply(&[Change::Remove(NodeId(60))]).unwrap();
        assert_eq!(r.removed, vec![NodeId(M1)]);
        assert_eq!(l.plot(NodeId(50)).map(|p| p.bucket), Some(Bucket(1)));
        assert!(!l.is_held(NodeId(50)));
        assert!(l.occupancy_matches());
    }

    #[test]
    fn a_full_region_gains_an_annex_too() {
        // City 10 x 10 = region (inner 8 x 8) = district (inner 6 x 6) =
        // module (inner 4 x 4) holding 16 files. A new file needs a module
        // annex (inner 2 x 2), which needs a district annex (inner 4 x 4),
        // which needs a region annex (inner 6 x 6), for which the city grows
        // east by 8 columns. Each annex lies in the one above it.
        const REGION: u64 = 6;
        let mut m = cont(M1, ContainerKind::Module, 1, "r/d/m");
        let mut plots = Vec::new();
        for i in 0..16u32 {
            let id = 100 + u64::from(i);
            m.files.push(file(id, &format!("r/d/m/f{id}")));
            plots.push(PlotRec {
                node: NodeId(id),
                parent: NodeId(M1),
                col: 3 + i % 4,
                row: 3 + i / 4,
                bucket: Bucket(0),
            });
        }
        let mut d = cont(DIST, ContainerKind::District, 1, "r/d");
        d.children = vec![m];
        let mut r = cont(REGION, ContainerKind::Region, 1, "r");
        r.children = vec![d];
        let mut city = cont(CITY, ContainerKind::City, 0, "");
        city.children = vec![r];
        let rec = |node: u64, kind, parent: Option<u64>, rect| ContainerRec {
            node: NodeId(node),
            kind,
            parent: parent.map(NodeId),
            rect,
        };
        let layout = Layout::new(
            (10, 10),
            vec![
                rec(CITY, ContainerKind::City, None, rect(0, 0, 10, 10)),
                rec(
                    REGION,
                    ContainerKind::Region,
                    Some(CITY),
                    rect(0, 0, 10, 10),
                ),
                rec(
                    DIST,
                    ContainerKind::District,
                    Some(REGION),
                    rect(1, 1, 8, 8),
                ),
                rec(M1, ContainerKind::Module, Some(DIST), rect(2, 2, 6, 6)),
            ],
            plots,
        );
        let mut l = LiveLayout::from_layout(layout, &city).unwrap();
        let before = l.layout();
        let r = l
            .apply(&[Change::Add(file(200, "r/d/m/new"), NodeId(M1))])
            .unwrap();
        assert!(moved(&r.moved).is_empty());
        for c in before.containers.iter().filter(|c| c.parent.is_some()) {
            assert_eq!(l.container(c.node).map(|x| x.rect), Some(c.rect));
        }
        assert_eq!(l.extent(), (18, 10));
        let ann = |c: u64| l.annexes_of(NodeId(c))[0];
        let (ar, ad, am) = (ann(REGION), ann(DIST), ann(M1));
        assert_eq!(rect_of(&l, ar.0), rect(10, 1, 8, 8));
        assert_eq!(rect_of(&l, ad.0), rect(11, 2, 6, 6));
        assert_eq!(rect_of(&l, am.0), rect(12, 3, 4, 4));
        assert_eq!(l.container(ar).unwrap().kind, ContainerKind::Region);
        assert_eq!(l.container(ar).unwrap().parent, Some(NodeId(CITY)));
        assert_eq!(l.container(ad).unwrap().parent, Some(ar));
        assert_eq!(l.container(am).unwrap().parent, Some(ad));
        // Closest to the previous sibling, file 115 at (6, 6): the annex's
        // south-west cell.
        assert_eq!(
            l.plot(NodeId(200)).map(|p| (p.parent, p.col, p.row)),
            Some((am, 13, 5))
        );
        check(&l);
        // Consumers that do not know annexes see three more containers.
        let c = crate::model::City::from(&l.layout());
        assert_eq!(
            (c.regions.len(), c.districts.len(), c.modules.len()),
            (2, 2, 2)
        );
        // The counts for the re-survey offer.
        let rep = l.annex_report();
        assert_eq!(rep.per_container.len(), 3);
        assert_eq!(rep.containers_over_one(), 0);
        assert_eq!(rep.annex_area, 64 + 36 + 16);
        assert_eq!(rep.container_area, 100 + 64 + 36 + rep.annex_area);
        // Reloading gives the same layout and the same next annex id.
        let tree_now = {
            let mut t = city.clone();
            t.children[0].children[0].children[0]
                .files
                .push(file(200, "r/d/m/new"));
            t
        };
        let mut again = LiveLayout::from_layout(l.layout(), &tree_now).unwrap();
        assert_eq!(again.layout(), l.layout());
        let next = [Change::Add(file(201, "r/d/m/z"), NodeId(M1))];
        for i in 0..4 {
            let mut more = next.clone();
            if let Change::Add(f, _) = &mut more[0] {
                f.id = NodeId(201 + i);
            }
            assert_eq!(l.apply(&more), again.apply(&more));
        }
        assert_eq!(again.layout(), l.layout());
        // Emptying the module's annex removes all three.
        l.apply(&[Change::Remove(NodeId(200))]).unwrap();
        let _ = l.apply(
            &(201..205)
                .map(|i| Change::Remove(NodeId(i)))
                .collect::<Vec<_>>(),
        );
        assert_eq!(l.annexes().1, 0);
        assert_eq!(l.layout().annexes, Vec::new());
        check(&l);
    }

    fn all_rules() -> Vec<(Growth, Rule3)> {
        let mut v = Vec::new();
        for g in [
            Growth::PushSouth,
            Growth::ParentFirst,
            Growth::Annex,
            Growth::Hybrid { per_mille: 1 },
        ] {
            for r in [Rule3::Sdd, Rule3::Nudge, Rule3::Hold] {
                v.push((g, r));
            }
        }
        v
    }

    fn replay_with(seed: u64, g: Growth, r3: Rule3, check_every: bool) -> (Layout, String) {
        let p = HistoryParams {
            seed,
            files: 1_500,
            commits: 300,
            files_per_module: 8,
            modules_per_district: 6,
        };
        let h = synthetic_history(&p);
        let mut live = LiveLayout::from_layout(survey(&h.tree), &h.tree).unwrap();
        live.set_growth(g);
        live.set_rule3(r3);
        let mut rp = Replay::from_live(live, 50);
        for b in &h.commits {
            rp.step(b).expect("never refused");
            if check_every {
                check(rp.live());
            }
        }
        (rp.live().layout(), rp.report().to_string())
    }

    #[test]
    fn every_candidate_keeps_the_invariants() {
        for (g, r3) in all_rules() {
            for seed in 1..=3 {
                replay_with(seed, g, r3, true);
            }
        }
    }

    #[test]
    fn every_candidate_is_deterministic() {
        for (g, r3) in all_rules() {
            assert_eq!(
                replay_with(7, g, r3, false),
                replay_with(7, g, r3, false),
                "{} {}",
                g.name(),
                r3.name()
            );
        }
    }

    #[test]
    fn annex_and_hold_move_only_files_the_history_moves() {
        let p = HistoryParams {
            seed: 3,
            files: 2_000,
            commits: 400,
            files_per_module: 8,
            modules_per_district: 6,
        };
        let h = synthetic_history(&p);
        let mut l = LiveLayout::from_layout(survey(&h.tree), &h.tree).unwrap();
        l.set_growth(Growth::Annex);
        l.set_rule3(Rule3::Hold);
        for b in &h.commits {
            // Files the batch moves to another container.
            let mut away = std::collections::BTreeSet::new();
            for c in b {
                match c {
                    Change::Rename { id, new_parent, .. } => {
                        if l.owner(l.plot(*id).unwrap().parent) != *new_parent {
                            away.insert(*id);
                        }
                    }
                    Change::AddContainer(c, _) => {
                        let mut st = vec![c];
                        while let Some(s) = st.pop() {
                            away.extend(s.files.iter().map(|f| f.id));
                            st.extend(&s.children);
                        }
                    }
                    _ => {}
                }
            }
            let r = l.apply(b).unwrap();
            for m in moved(&r.moved) {
                assert!(away.contains(&NodeId(m)), "file {m} moved");
            }
        }
        assert!(l.annexes().0 > 0, "the history fills some module");
    }
}
