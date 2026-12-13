//! Reach and landmarks (SDD 4.1, open question Q13).
//!
//! A file's reach is the number of other non-test files that depend on it,
//! directly or through other files, following edges the filter accepts
//! (dependency kinds at `Likely` or better for the SDD measure). Exactly:
//! for file `F`, the number of live files `D`, `D != F`, `D` not a test
//! file, with a path of accepted edges from `D` to `F`. `F` may be a test
//! file. Test files on the path count as steps; they are only never
//! counted themselves.
//!
//! # Method
//!
//! Files are condensed to strongly connected components ([`components`]).
//! Every file of a component has the same dependants outside it, so for a
//! file `F` in component `C`:
//!
//! `reach(F) = A(C) + nontest(C) - [F is not a test]`
//!
//! where `nontest(C)` counts the non-test files of `C` and `A(C)` counts the
//! non-test files of every component with a path to `C` (its ancestors).
//! `A` is a union, not a sum: two paths to the same dependant (a diamond)
//! count it once.
//!
//! `A` is computed by bitset propagation over the condensation, a block of
//! [`BLOCK_BITS`] source components at a time, so the full transitive
//! closure is never held. For one block, each source sets its own bit; the
//! bits flow from dependants to dependencies through the components the
//! block reaches, visited from the highest component number down (the
//! numbering is reverse topological, so every dependant of a component is
//! done before it); each reached component then adds the non-test weight
//! of the sources whose bits it holds. The cost of a block is the size of
//! the part of the graph its sources reach, times the words per mask.
//!
//! One shortcut keeps a large cycle cheap. The largest component is the
//! pivot `P`; `X` is `P` and every ancestor of `P`. Every descendant of `P`
//! has all of `X` among its ancestors, so a block drops the bits of its `X`
//! sources on the way into a descendant of `P`, and [`reach_finish`] adds
//! the weight of `X` to each descendant instead. Without it, every block
//! with a source above a large cycle walks the whole graph below it (on the
//! 1,000,000-file synthetic graph, 3.3 s instead of 0.5 s on one thread
//! of a 2.3 GHz Xeon cloud container).
//!
//! Blocks are independent: [`reach_blocks`] adds one range of sources into
//! a caller's accumulator, and the caller may run ranges on several threads
//! with an accumulator each and add the accumulators together. Integer
//! addition makes the result the same for any split or order. This crate
//! starts no threads.

use std::ops::Range;

use super::scc::{Components, Dense, components};
use super::{EdgeFilter, is_test};
use crate::memory::{Graph, Ix};

/// Words of 64 bits in one block's masks.
const WORDS: usize = 8;

/// Source components handled by one block.
pub const BLOCK_BITS: u32 = (WORDS * 64) as u32;

/// The condensation of a graph, ready for [`reach_blocks`].
#[derive(Clone, Debug, Default)]
pub struct ReachPlan {
    comps: Components,
    /// Component `c` depends on the components of `cond.row(c)`, all lower
    /// numbers.
    cond: Dense,
    /// Non-test files per component.
    weight: Vec<u32>,
    /// One bit per component: the pivot or one of its ancestors (set `X`).
    in_x: Vec<u64>,
    /// One bit per component: a descendant of the pivot, not the pivot.
    below: Vec<u64>,
    /// The non-test weight of `X`.
    x_weight: u32,
}

#[inline]
fn bit(set: &[u64], c: u32) -> bool {
    set[c as usize / 64] >> (c % 64) & 1 == 1
}

#[inline]
fn set_bit(set: &mut [u64], c: u32) {
    set[c as usize / 64] |= 1 << (c % 64);
}

impl ReachPlan {
    /// Condense the live files of `g` under `filter`.
    pub fn new(g: &Graph, filter: &EdgeFilter) -> ReachPlan {
        ReachPlan::from_components(g, components(g, filter))
    }

    /// Use components already computed (with the filter reach should use).
    pub fn from_components(g: &Graph, comps: Components) -> ReachPlan {
        let k = comps.len();
        let weight: Vec<u32> = (0..k as u32)
            .map(|c| comps.members(c).filter(|&f| !is_test(g, f)).count() as u32)
            .collect();
        let cond = {
            let (d, s) = (&comps.dense, &comps.scc);
            Dense::build((0..k as Ix).collect(), |c, row| {
                for &m in s.members(c as u32) {
                    row.extend(d.row(m).iter().map(|&t| s.comp[t as usize]));
                }
            })
        };
        // The pivot: the largest component, the lowest number on a tie.
        let pivot = (0..k as u32)
            .max_by_key(|&c| (comps.size(c), std::cmp::Reverse(c)))
            .unwrap_or(0);
        let words = k.div_ceil(64);
        let (mut in_x, mut below) = (vec![0u64; words], vec![0u64; words]);
        let mut x_weight = 0;
        if k > 0 {
            // Ancestors have higher numbers than their dependencies, so one
            // pass upwards from the pivot finds them all...
            set_bit(&mut in_x, pivot);
            x_weight += weight[pivot as usize];
            for c in pivot + 1..k as u32 {
                if cond.row(c).iter().any(|&d| bit(&in_x, d)) {
                    set_bit(&mut in_x, c);
                    x_weight += weight[c as usize];
                }
            }
            // ...and one pass downwards its descendants.
            for c in (0..=pivot).rev() {
                if c == pivot || bit(&below, c) {
                    for &d in cond.row(c) {
                        set_bit(&mut below, d);
                    }
                }
            }
        }
        ReachPlan {
            comps,
            cond,
            weight,
            in_x,
            below,
            x_weight,
        }
    }

    /// The number of components: the sources [`reach_blocks`] takes are
    /// `0..component_count()`.
    pub fn component_count(&self) -> u32 {
        self.comps.len() as u32
    }

    /// The components the plan was built from.
    pub fn components(&self) -> &Components {
        &self.comps
    }

    /// The source ranges of one block each, covering every component.
    pub fn blocks(&self) -> impl Iterator<Item = Range<u32>> + use<> {
        let k = self.component_count();
        (0..k.div_ceil(BLOCK_BITS)).map(move |b| b * BLOCK_BITS..((b + 1) * BLOCK_BITS).min(k))
    }

    /// A zeroed accumulator for [`reach_blocks`]: one `u32` per component,
    /// so 4 bytes per component (at most 4 MB at 1,000,000 files). A caller
    /// that runs blocks on several threads keeps one per thread, with one
    /// [`ReachScratch`] each (64 bytes per component plus 64 KB).
    pub fn accumulator(&self) -> Vec<u32> {
        vec![0; self.comps.len()]
    }

    /// Heap bytes held.
    pub fn heap_bytes(&self) -> usize {
        self.comps.heap_bytes()
            + 4 * (self.cond.nodes.capacity()
                + self.cond.off.capacity()
                + self.cond.adj.capacity()
                + self.weight.capacity())
            + 8 * (self.in_x.capacity() + self.below.capacity())
    }
}

/// Working memory for [`reach_blocks`], reused between calls.
#[derive(Debug, Default)]
pub struct ReachScratch {
    /// The bits each component holds in the current block (all zero
    /// between blocks).
    masks: Vec<[u64; WORDS]>,
    /// One bit per component: holds a mask still to pass on (all zero
    /// between blocks).
    pending: Vec<u64>,
    /// `table[k][v]`: the weight of the sources of byte `k` whose bits are
    /// set in `v`.
    table: Vec<[u32; 256]>,
}

impl ReachScratch {
    pub fn new() -> ReachScratch {
        ReachScratch::default()
    }

    /// Heap bytes held.
    pub fn heap_bytes(&self) -> usize {
        self.masks.capacity() * WORDS * 8
            + self.pending.capacity() * 8
            + self.table.capacity() * 256 * 4
    }
}

/// Add, for every component, the non-test weight of its ancestors among
/// the source components `sources` (component numbers; clamped to the
/// plan). `acc` must come from [`ReachPlan::accumulator`]. After every
/// source has been added once, by any split into ranges, [`reach_finish`]
/// turns the accumulator into reach per file.
pub fn reach_blocks(
    plan: &ReachPlan,
    sources: Range<u32>,
    scratch: &mut ReachScratch,
    acc: &mut [u32],
) {
    let k = plan.component_count();
    assert_eq!(acc.len(), k as usize, "accumulator from another plan");
    let end = sources.end.min(k);
    let mut lo = sources.start.min(end);
    let s = scratch;
    if s.masks.len() < k as usize {
        s.masks.resize(k as usize, [0; WORDS]);
        s.pending.resize((k as usize).div_ceil(64), 0);
    }
    if s.table.len() < WORDS * 8 {
        s.table.resize(WORDS * 8, [0; 256]);
    }
    while lo < end {
        let hi = (lo + BLOCK_BITS).min(end);
        block(plan, lo..hi, s, acc);
        lo = hi;
    }
}

/// One block of at most `BLOCK_BITS` sources.
fn block(plan: &ReachPlan, src: Range<u32>, s: &mut ReachScratch, acc: &mut [u32]) {
    // Weight tables for this block's bits.
    for (byte, t) in s.table.iter_mut().enumerate() {
        let base = src.start + byte as u32 * 8;
        t[0] = 0;
        for v in 1..256usize {
            let c = base + v.trailing_zeros();
            let w = if c < src.end {
                plan.weight[c as usize]
            } else {
                0
            };
            t[v] = t[v & (v - 1)] + w;
        }
    }
    // Sources with no weight add nothing; they still pass bits on when a
    // weighted source reaches them.
    // Bits of sources in X: dropped on the way into a descendant of the
    // pivot, which counts all of X at the end instead.
    let mut x_bits = [0u64; WORDS];
    let mut top = None;
    for c in src.clone() {
        if plan.weight[c as usize] == 0 {
            continue;
        }
        let own = c - src.start;
        s.masks[c as usize][own as usize / 64] |= 1 << (own % 64);
        s.pending[c as usize / 64] |= 1 << (c % 64);
        if bit(&plan.in_x, c) {
            x_bits[own as usize / 64] |= 1 << (own % 64);
        }
        top = Some(c);
    }
    let Some(top) = top else {
        return;
    };
    // Every dependency has a lower number than its dependant, so a scan
    // from the top down finds each component after all the components
    // that pass bits to it.
    for word in (0..=top as usize / 64).rev() {
        while s.pending[word] != 0 {
            let b = 63 - s.pending[word].leading_zeros();
            s.pending[word] &= !(1u64 << b);
            let c = (word * 64) as u32 + b;
            let m = std::mem::replace(&mut s.masks[c as usize], [0; WORDS]);
            let mut sum = 0u32;
            for (w, &bits) in m.iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                for b in 0..8 {
                    sum += s.table[w * 8 + b][(bits >> (b * 8)) as usize & 0xff];
                }
            }
            if src.contains(&c) {
                // The component itself is not its own ancestor.
                sum -= plan.weight[c as usize];
            }
            acc[c as usize] += sum;
            let mut x_free = m;
            let mut any_free = false;
            for w in 0..WORDS {
                x_free[w] &= !x_bits[w];
                any_free |= x_free[w] != 0;
            }
            for &d in plan.cond.row(c) {
                let pass = if !bit(&plan.below, d) {
                    &m
                } else if any_free {
                    &x_free
                } else {
                    continue;
                };
                let t = &mut s.masks[d as usize];
                for w in 0..WORDS {
                    t[w] |= pass[w];
                }
                s.pending[d as usize / 64] |= 1 << (d % 64);
            }
        }
    }
}

/// Reach per structure index from a complete accumulator: 0 for anything
/// that is not a live file.
pub fn reach_finish(g: &Graph, plan: &ReachPlan, acc: &[u32]) -> Vec<u32> {
    let mut out = vec![0; g.structure_len()];
    for c in 0..plan.component_count() {
        let inside = plan.weight[c as usize];
        let x = if bit(&plan.below, c) {
            plan.x_weight
        } else {
            0
        };
        for f in plan.comps.members(c) {
            let me = u32::from(!is_test(g, f));
            out[f as usize] = acc[c as usize] + x + inside - me;
        }
    }
    out
}

/// Reach of every file, indexed by structure index (0 for anything that is
/// not a live file), on one thread.
pub fn reach(g: &Graph, filter: &EdgeFilter) -> Vec<u32> {
    let plan = ReachPlan::new(g, filter);
    let mut acc = plan.accumulator();
    let mut scratch = ReachScratch::new();
    reach_blocks(&plan, 0..plan.component_count(), &mut scratch, &mut acc);
    reach_finish(g, &plan, &acc)
}

/// How many landmarks there are (SDD 4.1).
pub const LANDMARKS: usize = 10;

/// The landmarks: the ten live files with the highest reach, highest
/// first, ties broken by path bytes ascending. Fewer files give fewer.
/// `reach` is indexed by structure index, as [`reach`] returns it.
pub fn landmarks(g: &Graph, reach: &[u32]) -> Vec<Ix> {
    let mut files: Vec<Ix> = (0..g.structure_len().min(reach.len()) as Ix)
        .filter(|&n| g.is_live(n) && g.kind(n) == atlas_core::NodeKind::File)
        .collect();
    let order = |a: &Ix, b: &Ix| {
        (reach[*b as usize].cmp(&reach[*a as usize])).then(g.path(*a).cmp(g.path(*b)))
    };
    if files.len() > LANDMARKS {
        files.select_nth_unstable_by(LANDMARKS - 1, order);
        files.truncate(LANDMARKS);
    }
    files.sort_unstable_by(order);
    files
}

#[cfg(test)]
mod tests {
    use atlas_core::{Confidence, EdgeKind, NodeFlags, NodeKind};

    use super::*;
    use crate::query::hand::build;

    /// Reach by definition: one backward search per file.
    fn brute(g: &Graph, f: &EdgeFilter) -> Vec<u32> {
        let n = g.structure_len();
        let file = |m: Ix| g.is_live(m) && g.kind(m) == NodeKind::File;
        let mut out = vec![0; n];
        for t in 0..n as Ix {
            if !file(t) {
                continue;
            }
            let mut seen = vec![false; n];
            let mut stack = vec![t];
            seen[t as usize] = true;
            while let Some(v) = stack.pop() {
                for i in g.inc.row(v) {
                    let d = g.inc.target[i];
                    if f.accepts(g.inc.kind[i], g.inc.confidence[i]) && file(d) && !seen[d as usize]
                    {
                        seen[d as usize] = true;
                        stack.push(d);
                    }
                }
            }
            out[t as usize] = (0..n as Ix)
                .filter(|&d| d != t && seen[d as usize] && !is_test(g, d))
                .count() as u32;
        }
        out
    }

    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) % n
        }
    }

    const KINDS: [EdgeKind; 6] = [
        EdgeKind::Imports,
        EdgeKind::Calls,
        EdgeKind::UsesType,
        EdgeKind::Inherits,
        EdgeKind::Tests,
        EdgeKind::Reads,
    ];
    const CONF: [Confidence; 4] = [
        Confidence::Possible,
        Confidence::Likely,
        Confidence::Resolved,
        Confidence::Exact,
    ];

    /// A random graph: a module or two, `files` files (some tests), and
    /// about `degree` edges per file of mixed kinds and confidences.
    fn random(r: &mut Rng, files: usize, degree: u64) -> Graph {
        let mut nodes = vec![(NodeKind::Module, None), (NodeKind::Module, None)];
        for _ in 0..files {
            nodes.push((NodeKind::File, Some(r.below(2) as usize)));
        }
        let mut edges = Vec::new();
        for s in 2..files + 2 {
            for _ in 0..r.below(2 * degree + 1) {
                // Now and then an edge to a module: ignored.
                let t = if r.below(40) == 0 {
                    0
                } else {
                    2 + r.below(files as u64) as usize
                };
                let k = KINDS[r.below(6) as usize];
                let c = CONF[r.below(4) as usize];
                edges.push((s, t, k, c));
            }
        }
        edges.sort_by_key(|e| (e.0, e.1, e.2));
        edges.dedup_by_key(|e| (e.0, e.1, e.2));
        let (mut g, ix) = build(&nodes, &edges);
        for l in 2..files + 2 {
            if r.below(5) == 0 {
                g.s.flags[ix[l] as usize] = NodeFlags::TEST;
            }
        }
        g
    }

    #[test]
    fn equals_brute_force_on_random_graphs() {
        let mut r = Rng(311);
        let f = EdgeFilter::dependencies();
        for round in 0..2000 {
            let files = 1 + r.below(60) as usize;
            let degree = 1 + r.below(3);
            let g = random(&mut r, files, degree);
            assert_eq!(reach(&g, &f), brute(&g, &f), "round {round}");
        }
    }

    #[test]
    fn equals_brute_force_across_blocks_and_splits() {
        let mut r = Rng(7);
        let f = EdgeFilter::dependencies();
        for _ in 0..3 {
            // Sparse, so there are well over one block of components.
            let g = random(&mut r, 1500, 1);
            let want = brute(&g, &f);
            assert_eq!(reach(&g, &f), want);
            let plan = ReachPlan::new(&g, &f);
            assert!(plan.component_count() > BLOCK_BITS);
            // Uneven ranges, run backwards, each into its own accumulator.
            let k = plan.component_count();
            let cuts = [0, 3, 700, 701, 1200, k];
            let mut total = plan.accumulator();
            for w in cuts.windows(2).rev() {
                let mut acc = plan.accumulator();
                reach_blocks(&plan, w[0]..w[1], &mut ReachScratch::new(), &mut acc);
                for (t, a) in total.iter_mut().zip(acc) {
                    *t += a;
                }
            }
            assert_eq!(reach_finish(&g, &plan, &total), want);
        }
    }

    // Module 0; files 1..=7.
    fn file_graph(edges: &[(usize, usize)], tests: &[usize]) -> (Graph, Vec<Ix>) {
        let mut nodes = vec![(NodeKind::Module, None)];
        nodes.extend([(NodeKind::File, Some(0)); 7]);
        let e: Vec<_> = edges
            .iter()
            .map(|&(a, b)| (a, b, EdgeKind::Imports, Confidence::Resolved))
            .collect();
        let (mut g, ix) = build(&nodes, &e);
        for &t in tests {
            g.s.flags[ix[t] as usize] = NodeFlags::TEST;
        }
        (g, ix)
    }

    fn reach_of(g: &Graph, ix: &[Ix]) -> Vec<u32> {
        let r = reach(g, &EdgeFilter::dependencies());
        ix.iter().map(|&i| r[i as usize]).collect()
    }

    #[test]
    fn a_diamond_counts_each_dependant_once() {
        // 1 -> 2 -> 4, 1 -> 3 -> 4, 5 -> 1.
        let (g, ix) = file_graph(&[(1, 2), (1, 3), (2, 4), (3, 4), (5, 1)], &[]);
        assert_eq!(reach_of(&g, &ix), [0, 1, 2, 2, 4, 0, 0, 0]);
    }

    #[test]
    fn a_cycle_of_three_with_a_tail() {
        // 1 -> 2 -> 3 -> 1, 4 -> 1, 3 -> 5, 6 -> 6 (self edge), 7 alone.
        let (g, ix) = file_graph(&[(1, 2), (2, 3), (3, 1), (4, 1), (3, 5), (6, 6)], &[]);
        assert_eq!(reach_of(&g, &ix), [0, 3, 3, 3, 0, 4, 0, 0]);
    }

    #[test]
    fn test_files_are_steps_and_targets_but_never_counted() {
        // 1 (test) -> 2 -> 3; 4 -> 5 (test) -> 3; 6 -> 1.
        let (g, ix) = file_graph(&[(1, 2), (2, 3), (4, 5), (5, 3), (6, 1)], &[1, 5]);
        // 2: 6 through test 1. 3: 2, 4, 6. 5 (a test): 4.
        assert_eq!(reach_of(&g, &ix), [0, 1, 1, 3, 0, 1, 0, 0]);
    }

    #[test]
    fn possible_and_other_kinds_are_ignored() {
        let nodes = [
            (NodeKind::Module, None),
            (NodeKind::File, Some(0)),
            (NodeKind::File, Some(0)),
            (NodeKind::File, Some(0)),
        ];
        let edges = [
            (1, 3, EdgeKind::Imports, Confidence::Possible),
            (2, 3, EdgeKind::Tests, Confidence::Exact),
            (2, 3, EdgeKind::Reads, Confidence::Exact),
            (1, 2, EdgeKind::Calls, Confidence::Likely),
        ];
        let (g, ix) = build(&nodes, &edges);
        assert_eq!(reach_of(&g, &ix), [0, 0, 1, 0]);
        let r = reach(&g, &EdgeFilter::dependencies().including_possible());
        assert_eq!(r[ix[3] as usize], 1);
    }

    #[test]
    fn landmarks_break_ties_by_path() {
        // Twelve files; reach given directly. Paths are "n1".."n12", so
        // "n10" < "n11" < "n12" < "n2" in bytes.
        let mut nodes = vec![(NodeKind::Module, None)];
        nodes.extend([(NodeKind::File, Some(0)); 12]);
        let (g, ix) = build(&nodes, &[]);
        let mut r = vec![0; g.structure_len()];
        let by_logical = [0, 5, 9, 5, 1, 1, 1, 1, 1, 0, 5, 5, 5];
        for (l, &v) in by_logical.iter().enumerate() {
            r[ix[l] as usize] = v;
        }
        let want: Vec<Ix> = [2, 1, 10, 11, 12, 3, 4, 5, 6, 7]
            .iter()
            .map(|&l| ix[l])
            .collect();
        assert_eq!(landmarks(&g, &r), want);
        // Fewer than ten files.
        let (g, ix) = file_graph(&[(1, 2), (3, 2), (2, 4)], &[]);
        let r = reach(&g, &EdgeFilter::dependencies());
        let l = landmarks(&g, &r);
        assert_eq!(l.len(), 7);
        assert_eq!(&l[..2], &[ix[4], ix[2]]);
    }

    #[test]
    fn empty_graph() {
        let g = Graph::default();
        assert!(reach(&g, &EdgeFilter::dependencies()).is_empty());
        assert!(landmarks(&g, &[]).is_empty());
    }
}
