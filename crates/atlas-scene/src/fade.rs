//! Cross-fades between levels of detail (SDD 4.2: "A switch cross-fades
//! over 200 ms"), kept within the caps (SDD 19, decision 0004).
//!
//! A change is found by comparing the previous frame's target cut with this
//! frame's. Merged blocks belong to their tile (a tile's blocks are not its
//! children's), so the unit of a fade is the largest tile where the two cuts
//! differ: everything the old cut drew under it fades out while everything
//! the new cut draws under it fades in. Pure bookkeeping: no GPU, no clock
//! of its own.

use std::collections::BTreeMap;

use atlas_layout::NO_NODE;

use crate::data::{Rep, SceneData};
use atlas_layout::Span;

use crate::input::{SHAPE_COUNT, Shape};
use crate::select::{Selection, SelectionStats};
use crate::view::View;

/// One running cross-fade over the tile `node`.
#[derive(Clone, Debug, PartialEq)]
pub struct Fade {
    /// The largest tile the change covers.
    pub node: u32,
    /// The old form: tiles and levels drawn under `node` before the change,
    /// in node order. Drawn as [`crate::BatchFade::Out`].
    pub out: Vec<(u32, Rep)>,
    /// The new form: the tiles of the current target cut under `node`, in
    /// node order. Drawn as [`crate::BatchFade::In`].
    pub inc: Vec<(u32, Rep)>,
    /// Clock time the fade started, ms. A fade that turned back has its
    /// start moved so that its progress carries on from where it was.
    pub start_ms: f64,
}

impl Fade {
    /// Progress at `now_ms` of a fade lasting `fade_ms`: 0.0 shows only the
    /// old form, 1.0 only the new.
    #[must_use]
    pub fn progress(&self, now_ms: f64, fade_ms: f64) -> f64 {
        if fade_ms <= 0.0 {
            return 1.0;
        }
        ((now_ms - self.start_ms) / fade_ms).clamp(0.0, 1.0)
    }

    /// When the fade ends, ms.
    #[must_use]
    pub fn end_ms(&self, fade_ms: f64) -> f64 {
        self.start_ms + fade_ms
    }
}

/// No level recorded for a tile.
const NONE: u8 = u8::MAX;

/// What [`plan`] reads of the frame.
pub(crate) struct Frame<'a> {
    pub scene: &'a SceneData,
    pub view: &'a View,
    pub prev: &'a Selection,
    /// This frame's target: the level of each tile in the cut, or `NONE`.
    pub rep_of: &'a [u8],
    pub now_ms: f64,
    pub fade_ms: f64,
}

/// What the caps allow.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget {
    /// Instances left after the target cut.
    pub instances: u32,
    /// Draw calls for all batches, target included (plates and ground
    /// already kept back).
    pub draws: u32,
}

/// Instances the outgoing form of `fade` adds to the frame.
pub(crate) fn instance_cost(scene: &SceneData, fade: &Fade) -> u32 {
    fade.out.iter().map(|&(n, r)| scene.span(n, r).len()).sum()
}

/// The non-empty ranges a tile draws at `rep`, with their array.
fn tile_ranges(scene: &SceneData, node: u32, rep: Rep) -> impl Iterator<Item = (usize, Span)> {
    let shapes = (rep == Rep::Buildings).then(|| {
        Shape::ALL
            .into_iter()
            .map(move |s| (s.index(), scene.shape_span(node, s)))
    });
    let block = match rep {
        Rep::Buildings => None,
        Rep::Modules => Some((SHAPE_COUNT, scene.span(node, rep))),
        Rep::Districts => Some((SHAPE_COUNT + 1, scene.span(node, rep))),
        Rep::Regions => Some((SHAPE_COUNT + 2, scene.span(node, rep))),
    };
    shapes
        .into_iter()
        .flatten()
        .chain(block)
        .filter(|(_, s)| !s.is_empty())
}

/// The batches a set of drawn ranges makes, counted exactly as
/// `select::finish` merges them: per array and fade side, a range joins
/// the one that ends where it starts if both share an anchor.
#[derive(Default)]
pub(crate) struct RunSet {
    /// (array, fade key, start) to anchor, and the same by end.
    by_start: BTreeMap<(usize, (u8, u32), u32), u32>,
    by_end: BTreeMap<(usize, (u8, u32), u32), u32>,
    ranges: u32,
    joins: u32,
}

impl RunSet {
    pub(crate) fn batches(&self) -> u32 {
        self.ranges - self.joins
    }

    fn add_range(&mut self, array: usize, key: (u8, u32), r: Span, anchor: u32) {
        self.ranges += 1;
        self.joins += u32::from(self.by_end.get(&(array, key, r.start)) == Some(&anchor));
        self.joins += u32::from(self.by_start.get(&(array, key, r.end)) == Some(&anchor));
        self.by_start.insert((array, key, r.start), anchor);
        self.by_end.insert((array, key, r.end), anchor);
    }

    fn remove_range(&mut self, array: usize, key: (u8, u32), r: Span, anchor: u32) {
        self.by_start.remove(&(array, key, r.start));
        self.by_end.remove(&(array, key, r.end));
        self.ranges -= 1;
        self.joins -= u32::from(self.by_end.get(&(array, key, r.start)) == Some(&anchor));
        self.joins -= u32::from(self.by_start.get(&(array, key, r.end)) == Some(&anchor));
    }

    /// Adds every range tile `node` draws at `rep` on fade side `key`.
    pub(crate) fn add(&mut self, scene: &SceneData, node: u32, rep: Rep, key: (u8, u32)) {
        let anchor = scene.nodes[node as usize].anchor;
        for (a, r) in tile_ranges(scene, node, rep) {
            self.add_range(a, key, r, anchor);
        }
    }

    /// Removes what [`RunSet::add`] added.
    pub(crate) fn remove(&mut self, scene: &SceneData, node: u32, rep: Rep, key: (u8, u32)) {
        let anchor = scene.nodes[node as usize].anchor;
        for (a, r) in tile_ranges(scene, node, rep) {
            self.remove_range(a, key, r, anchor);
        }
    }

    /// Draws `fade` at progress key `t`: its new form moves from the solid
    /// side to the incoming one, its old form is added outgoing.
    fn apply(&mut self, scene: &SceneData, fade: &Fade, t: u32) {
        for &(n, r) in &fade.inc {
            self.remove(scene, n, r, SOLID);
            self.add(scene, n, r, (1, t));
        }
        for &(n, r) in &fade.out {
            self.add(scene, n, r, (2, t));
        }
    }

    /// Undoes [`RunSet::apply`].
    fn undo(&mut self, scene: &SceneData, fade: &Fade, t: u32) {
        for &(n, r) in &fade.out {
            self.remove(scene, n, r, (2, t));
        }
        for &(n, r) in &fade.inc {
            self.remove(scene, n, r, (1, t));
            self.add(scene, n, r, SOLID);
        }
    }
}

/// Fade key of a solid batch (`BatchFade::key`).
const SOLID: (u8, u32) = (0, 0);

/// Whether `node` is `ancestor` or lies under it.
fn under(scene: &SceneData, mut node: u32, ancestor: u32) -> bool {
    loop {
        if node == ancestor {
            return true;
        }
        node = scene.tree.nodes[node as usize].parent;
        if node == NO_NODE {
            return false;
        }
    }
}

/// Whether two forms of one area look different. Buildings are the same
/// records whichever tiles draw them, so a change between building tiles
/// only (a tile split to drop what is out of view) is not one.
fn differ(old: &[(u32, Rep)], new: &[(u32, Rep)]) -> bool {
    old != new
        && !(old.iter().all(|i| i.1 == Rep::Buildings) && new.iter().all(|i| i.1 == Rep::Buildings))
}

/// The fades to draw this frame, admitted within `budget`. Updates the fade
/// counts in `stats`.
pub(crate) fn plan(f: &Frame<'_>, mut budget: Budget, stats: &mut SelectionStats) -> Vec<Fade> {
    let scene = f.scene;
    let tree = &scene.tree;
    let n_nodes = tree.nodes.len();
    // A previous selection over another tile tree has nothing to fade from.
    if f.prev.levels_len() != n_nodes || f.rep_of.len() != n_nodes {
        return Vec::new();
    }
    let mut old_rep = vec![NONE; n_nodes];
    for &(m, r) in &f.prev.cut {
        old_rep[m as usize] = r as u8;
    }
    let marked = |i: u32| old_rep[i as usize] != NONE || f.rep_of[i as usize] != NONE;
    // The topmost tile at or above `x` that either cut draws.
    let top = |x: u32| {
        let mut i = x;
        let mut t = x;
        loop {
            let p = tree.nodes[i as usize].parent;
            if p == NO_NODE {
                return t;
            }
            if marked(p) {
                t = p;
            }
            i = p;
        }
    };

    // Old and new items, grouped by the topmost tile over them.
    type Items = Vec<(u32, Rep)>;
    let mut groups: BTreeMap<u32, (Items, Items)> = BTreeMap::new();
    for &(m, r) in &f.prev.cut {
        groups.entry(top(m)).or_default().0.push((m, r));
    }
    for (i, &r) in f.rep_of.iter().enumerate() {
        if r != NONE {
            let i = i as u32;
            groups
                .entry(top(i))
                .or_default()
                .1
                .push((i, Rep::ALL[usize::from(r)]));
        }
    }
    // Groups where both cuts draw something and the cuts differ.
    let moved: Vec<u32> = groups
        .iter()
        .filter(|(_, (o, n))| !o.is_empty() && !n.is_empty() && o != n)
        .map(|(&r, _)| r)
        .collect();

    let running: Vec<&Fade> = f
        .prev
        .fades
        .iter()
        .filter(|fd| fd.progress(f.now_ms, f.fade_ms) < 1.0)
        .collect();

    // The new items under each running fade.
    let mut cur_of: BTreeMap<u32, Items> = running.iter().map(|fd| (fd.node, Vec::new())).collect();
    if !cur_of.is_empty() {
        for (i, &r) in f.rep_of.iter().enumerate() {
            if r == NONE {
                continue;
            }
            let mut a = i as u32;
            loop {
                if let Some(c) = cur_of.get_mut(&a) {
                    c.push((i as u32, Rep::ALL[usize::from(r)]));
                    break;
                }
                a = tree.nodes[a as usize].parent;
                if a == NO_NODE {
                    break;
                }
            }
        }
    }

    // (running, size on screen, fade)
    let mut candidates: Vec<(bool, f64, Fade)> = Vec::new();
    let mut replaced = 0u32;
    for fd in &running {
        // A change at a larger tile around this fade replaces it.
        let above = moved
            .iter()
            .any(|&r| r != fd.node && under(scene, fd.node, r));
        if above {
            replaced += 1;
            continue;
        }
        let cur = cur_of.remove(&fd.node).unwrap_or_default();
        if cur.is_empty() {
            // Out of view: nothing left to fade.
            continue;
        }
        let fade = if cur == fd.out {
            // Turned back: run backwards from the same point.
            let t = fd.progress(f.now_ms, f.fade_ms);
            Fade {
                node: fd.node,
                out: fd.inc.clone(),
                inc: cur,
                start_ms: f.now_ms - (1.0 - t) * f.fade_ms,
            }
        } else {
            Fade {
                node: fd.node,
                out: fd.out.clone(),
                inc: cur,
                start_ms: fd.start_ms,
            }
        };
        candidates.push((true, size_px(f, fd.node), fade));
    }
    for &r in &moved {
        // A change inside a running fade is part of it.
        if running.iter().any(|fd| under(scene, r, fd.node)) {
            continue;
        }
        let (old, new) = &groups[&r];
        if !differ(old, new) {
            continue;
        }
        candidates.push((
            false,
            size_px(f, r),
            Fade {
                node: r,
                out: old.clone(),
                inc: new.clone(),
                start_ms: f.now_ms,
            },
        ));
    }

    // Running fades first, then the largest on screen; node for ties.
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.total_cmp(&a.1))
            .then(a.2.node.cmp(&b.2.node))
    });
    let mut fades = Vec::with_capacity(candidates.len());
    let mut runs = RunSet::default();
    if !candidates.is_empty() {
        for (i, &r) in f.rep_of.iter().enumerate() {
            if r != NONE {
                runs.add(scene, i as u32, Rep::ALL[usize::from(r)], SOLID);
            }
        }
    }
    for (running, _, fade) in candidates {
        let i = instance_cost(scene, &fade);
        let t = (fade.progress(f.now_ms, f.fade_ms) as f32).to_bits();
        if i > budget.instances {
            stats.popped += 1;
            continue;
        }
        runs.apply(scene, &fade, t);
        if runs.batches() <= budget.draws {
            budget.instances -= i;
            stats.fades_started += u32::from(!running);
            fades.push(fade);
        } else {
            runs.undo(scene, &fade, t);
            stats.popped += 1;
        }
    }
    stats.fades_replaced += replaced;
    fades.sort_by_key(|fd| fd.node);
    fades
}

/// Size of a tile on screen at its nearest point, px.
fn size_px(f: &Frame<'_>, node: u32) -> f64 {
    let (near, _) = f.view.distance_range(&f.scene.nodes[node as usize].bounds);
    let side = f64::from(f.scene.tree.nodes[node as usize].rect.w);
    let p = side * f.view.px_per_cell(near);
    if p.is_finite() { p } else { f64::MAX }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{SceneInput, synthetic_input, synthetic_unit_count};
    use atlas_layout::{SyntheticParams, TileTree, generate};

    fn scene() -> SceneData {
        let city = generate(&SyntheticParams {
            buildings: 20_000,
            seed: 7,
            ..SyntheticParams::default()
        });
        let files = synthetic_input(&city, 7);
        let tree = TileTree::build(&city, 64);
        SceneData::build(
            &SceneInput::new(&city, &files, synthetic_unit_count(&city)),
            tree,
        )
    }

    /// A tile whose children all have district and module blocks.
    fn tile(scene: &SceneData) -> (u32, Vec<u32>) {
        for (i, n) in scene.tree.nodes.iter().enumerate() {
            if n.is_leaf() {
                continue;
            }
            let kids: Vec<u32> = (n.children().start..n.children().end).collect();
            let full = |c: u32| {
                !scene.span(c, Rep::Districts).is_empty() && !scene.span(c, Rep::Modules).is_empty()
            };
            if kids.len() >= 2 && kids.iter().all(|&c| full(c)) && full(i as u32) {
                return (i as u32, kids);
            }
        }
        panic!("no tile with full children");
    }

    fn view() -> View {
        let m = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0, 10.0],
        ];
        View::from_view_proj(
            m,
            [0.0, 0.0, 10.0],
            100.0,
            std::f64::consts::FRAC_PI_2,
            crate::view::ViewProjection::Perspective,
        )
    }

    const BIG: Budget = Budget {
        instances: u32::MAX,
        draws: u32::MAX,
    };

    fn run(
        scene: &SceneData,
        prev: &Selection,
        new: &[(u32, Rep)],
        now_ms: f64,
    ) -> (Vec<Fade>, SelectionStats) {
        let mut rep_of = vec![NONE; scene.tree.nodes.len()];
        for &(n, r) in new {
            rep_of[n as usize] = r as u8;
        }
        let mut stats = SelectionStats::default();
        let v = view();
        let fades = plan(
            &Frame {
                scene,
                view: &v,
                prev,
                rep_of: &rep_of,
                now_ms,
                fade_ms: 200.0,
            },
            BIG,
            &mut stats,
        );
        (fades, stats)
    }

    fn at(kids: &[u32], rep: Rep) -> Vec<(u32, Rep)> {
        kids.iter().map(|&c| (c, rep)).collect()
    }

    #[test]
    fn a_change_starts_one_fade_over_the_largest_tile() {
        let s = scene();
        let n = s.tree.nodes.len();
        let (g, kids) = tile(&s);
        // A district block splitting into its children's module blocks.
        let prev = Selection::for_test(vec![(g, Rep::Districts)], Vec::new(), n);
        let new = at(&kids, Rep::Modules);
        let (fades, stats) = run(&s, &prev, &new, 50.0);
        assert_eq!(fades.len(), 1);
        assert_eq!(fades[0].node, g);
        assert_eq!(fades[0].out, vec![(g, Rep::Districts)]);
        assert_eq!(fades[0].inc, new);
        assert_eq!(fades[0].start_ms, 50.0);
        assert_eq!(stats.fades_started, 1);
        // Same inputs, same fades.
        assert_eq!(run(&s, &prev, &new, 50.0).0, fades);
    }

    #[test]
    fn a_change_inside_a_running_fade_is_absorbed() {
        let s = scene();
        let n = s.tree.nodes.len();
        let (g, kids) = tile(&s);
        let running = Fade {
            node: g,
            out: vec![(g, Rep::Districts)],
            inc: vec![(g, Rep::Modules)],
            start_ms: 0.0,
        };
        let prev = Selection::for_test(vec![(g, Rep::Modules)], vec![running], n);
        // The module block splits into its children while fading in.
        let new = at(&kids, Rep::Modules);
        let (fades, stats) = run(&s, &prev, &new, 80.0);
        assert_eq!(fades.len(), 1);
        assert_eq!(fades[0].node, g);
        assert_eq!(fades[0].out, vec![(g, Rep::Districts)], "old form kept");
        assert_eq!(fades[0].inc, new, "new form follows the target");
        assert_eq!(fades[0].start_ms, 0.0, "not restarted");
        assert_eq!(stats.fades_started, 0);
    }

    #[test]
    fn a_change_above_a_running_fade_replaces_it() {
        let s = scene();
        let n = s.tree.nodes.len();
        let (g, kids) = tile(&s);
        let c = kids[0];
        let running = Fade {
            node: c,
            out: vec![(c, Rep::Districts)],
            inc: vec![(c, Rep::Modules)],
            start_ms: 0.0,
        };
        let mut old = at(&kids, Rep::Districts);
        old[0].1 = Rep::Modules;
        let prev = Selection::for_test(old.clone(), vec![running], n);
        let new = vec![(g, Rep::Districts)];
        let (fades, stats) = run(&s, &prev, &new, 80.0);
        assert_eq!(fades.len(), 1);
        assert_eq!(fades[0].node, g);
        assert_eq!(fades[0].out, old);
        assert_eq!(fades[0].inc, new);
        assert_eq!(fades[0].start_ms, 80.0);
        assert_eq!((stats.fades_started, stats.fades_replaced), (1, 1));
    }

    #[test]
    fn a_fade_that_turns_back_runs_backwards_from_its_progress() {
        let s = scene();
        let n = s.tree.nodes.len();
        let (g, kids) = tile(&s);
        let old = vec![(g, Rep::Districts)];
        let new = at(&kids, Rep::Modules);
        let running = Fade {
            node: g,
            out: old.clone(),
            inc: new.clone(),
            start_ms: 0.0,
        };
        let prev = Selection::for_test(new.clone(), vec![running], n);
        // At 50 ms (t = 0.25) the target goes back.
        let (fades, stats) = run(&s, &prev, &old, 50.0);
        assert_eq!(fades.len(), 1);
        assert_eq!((fades[0].out.clone(), fades[0].inc.clone()), (new, old));
        assert!((fades[0].progress(50.0, 200.0) - 0.75).abs() < 1e-12);
        assert_eq!(stats.fades_started, 0);
    }

    #[test]
    fn buildings_regrouped_are_not_a_change_and_caps_pop() {
        let s = scene();
        let n = s.tree.nodes.len();
        // A building-level tile split into its children: same buildings.
        let g = (0..n as u32)
            .find(|&i| {
                let t = &s.tree.nodes[i as usize];
                !t.is_leaf() && s.allows(i, Rep::Buildings) && !s.span(i, Rep::Buildings).is_empty()
            })
            .unwrap();
        let t = &s.tree.nodes[g as usize];
        let kids: Vec<u32> = (t.children().start..t.children().end).collect();
        let prev = Selection::for_test(vec![(g, Rep::Buildings)], Vec::new(), n);
        let (fades, _) = run(&s, &prev, &at(&kids, Rep::Buildings), 0.0);
        assert!(fades.is_empty());
        // A real change with no room left pops.
        let (g, kids) = tile(&s);
        let prev = Selection::for_test(vec![(g, Rep::Districts)], Vec::new(), n);
        let mut rep_of = vec![NONE; n];
        for &c in &kids {
            rep_of[c as usize] = Rep::Modules as u8;
        }
        let mut stats = SelectionStats::default();
        let v = view();
        let fades = plan(
            &Frame {
                scene: &s,
                view: &v,
                prev: &prev,
                rep_of: &rep_of,
                now_ms: 0.0,
                fade_ms: 200.0,
            },
            Budget {
                instances: 0,
                draws: u32::MAX,
            },
            &mut stats,
        );
        assert!(fades.is_empty());
        assert_eq!(stats.popped, 1);
    }
}
