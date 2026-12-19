//! Tests edges and the tests-that-reach-it count (SDD 6.1, 9; open question
//! Q23, default: derived in the measure stage, not written by the resolver).
//!
//! A test file is a live file with the `TEST` flag, which the index sets by
//! the SDD 4.1 path rule or by the test marker the parser finds in the file
//! (Rust file-level `#![cfg(test)]` or a standalone test function, a Python `pytest` or
//! `unittest` import, a JavaScript or TypeScript test-framework import).
//!
//! **Inline tests (issue #479).** Test code inside a Rust source file (a
//! `#[cfg(test)]` module, an item under a module's `#![cfg(test)]`,
//! a `#[test]` function in such a module) does not make it a test file: the
//! lenses and the unused rules read the file's flag. The parser flags each
//! such symbol `TEST`, and an edge from inside it starts at the symbol, so
//! [`inline_tests`] reads from the store the live non-test Rust files with
//! a `TEST` symbol (*inline origins*) and the edges that start at those
//! symbols. An inline origin is one test origin, counted once per file:
//!
//! * it reaches itself (the file counts in its own `TestsReaching`) and,
//!   as a test file does, everything it reaches through dependency edges
//!   at file grain: once the file is reached, so is all it depends on;
//! * its Tests edges are those of its test symbols' own dependency edges,
//!   by the rule below. A `use` inside the test module is written from the
//!   file, not from a symbol, so it alone makes no Tests edge.
//!
//! * **Tests edges.** One edge from a test file to each non-test file it
//!   has a direct dependency edge to (imports, calls, uses type, inherits,
//!   `Likely` or better, at file grain). Its confidence is the highest of
//!   those edges, its count their summed counts. No sites: the edges are
//!   owned by the measure stage and rewritten as a whole.
//! * **`TestsReaching`.** For every live file, the number of distinct test
//!   files and inline origins with a path of such dependency edges to it,
//!   through any files; a test file itself is not counted, an inline origin
//!   is.
//!
//! The count is a bitset propagation over the condensation of the file
//! graph (its strongly connected components, numbered so that a dependency
//! has a lower number than its dependant): a block of up to 512 source
//! components, each holding test files, sets one bit each; the bits flow
//! from the highest component down to every component reached, which adds
//! the test files of the sources whose bits it holds. Blocks are
//! independent and their counts add up, so the result does not depend on
//! the thread count.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::{AtlasError, Confidence, EdgeKind, Lang, NodeFlags, NodeId, NodeKind, Result};
use atlas_graph::memory::{Graph, Ix, SYMBOL_BIT};
use atlas_graph::query::EdgeFilter;
use atlas_graph::query::scc::Components;
use atlas_graph::{EdgeRow, Store};
use rayon::prelude::*;

/// Words of 64 bits in one block's masks.
const WORDS: usize = 8;
/// Source components per block.
const BLOCK: usize = WORDS * 64;

/// What [`tests_measure`] found.
#[derive(Clone, Debug, Default)]
pub struct TestsMeasure {
    /// Tests edges, sorted by (src, dst) as signed ids.
    pub edges: Vec<EdgeRow>,
    /// Tests that reach each file, by structure index (0 for anything that
    /// is not a live file).
    pub reaching: Vec<u32>,
    /// Live test files.
    pub test_files: u64,
    /// Live non-test files with inline tests that count as test origins.
    pub inline_files: u64,
}

/// Rust source files with inline tests, as [`inline_tests`] read them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineTests {
    /// Non-test Rust files with at least one `TEST` symbol, sorted by
    /// signed id.
    pub files: Vec<NodeId>,
    /// Edges that start at a `TEST` symbol of one of those files, with the
    /// target projected to its file: (file, target file, kind, confidence,
    /// count), sorted. Not yet filtered by kind or confidence.
    pub edges: Vec<(NodeId, NodeId, EdgeKind, Confidence, u32)>,
}

/// Read the inline origins and their edges from `store` (one scan of the
/// symbol rows of `node`; the edges by their source key).
pub fn inline_tests(store: &Store) -> Result<InlineTests> {
    let db = |e: &dyn std::fmt::Display| AtlasError::Store(e.to_string());
    let conn = store.raw_connection();
    let sym = i64::from(NodeKind::Symbol.value());
    let file = i64::from(NodeKind::File.value());
    let test = i64::from(NodeFlags::TEST.bits());
    let rust = i64::from(Lang::Rust.value());
    let mut st = conn
        .prepare(
            "SELECT DISTINCT f.hash FROM node s JOIN node f ON f.id = s.file \
             WHERE s.kind = ?1 AND (s.flags & ?3) != 0 AND f.kind = ?2 \
             AND (f.flags & ?3) = 0 AND f.lang = ?4",
        )
        .map_err(|e| db(&e))?;
    let mut rows = st.query([sym, file, test, rust]).map_err(|e| db(&e))?;
    let mut files = Vec::new();
    while let Some(r) = rows.next().map_err(|e| db(&e))? {
        files.push(NodeId::from_i64(r.get(0).map_err(|e| db(&e))?));
    }
    drop(rows);
    files.sort_unstable_by_key(|f| f.as_i64());
    let mut st = conn
        .prepare(
            "SELECT f.hash, CASE WHEN b.kind = ?1 THEN fb.hash ELSE b.hash END, \
             e.kind, e.confidence, e.count \
             FROM node f JOIN node s ON s.file = f.id JOIN edge e ON e.src = s.id \
             JOIN node b ON b.id = e.dst LEFT JOIN node fb ON fb.id = b.file \
             WHERE f.hash = ?2 AND s.kind = ?1 AND (s.flags & ?3) != 0",
        )
        .map_err(|e| db(&e))?;
    let mut edges = Vec::new();
    for &f in &files {
        let mut rows = st.query([sym, f.as_i64(), test]).map_err(|e| db(&e))?;
        while let Some(r) = rows.next().map_err(|e| db(&e))? {
            let Some(dst) = r.get::<_, Option<i64>>(1).map_err(|e| db(&e))? else {
                continue;
            };
            let kind: u8 = r.get(2).map_err(|e| db(&e))?;
            let conf: u8 = r.get(3).map_err(|e| db(&e))?;
            let (Some(kind), Some(conf)) =
                (EdgeKind::from_value(kind), Confidence::from_value(conf))
            else {
                return Err(AtlasError::Store(format!(
                    "bad edge kind {kind} or confidence {conf}"
                )));
            };
            edges.push((
                f,
                NodeId::from_i64(dst),
                kind,
                conf,
                r.get(4).map_err(|e| db(&e))?,
            ));
        }
    }
    edges.sort_unstable_by_key(|&(a, b, k, c, n)| (a.as_i64(), b.as_i64(), k.value(), c, n));
    Ok(InlineTests { files, edges })
}

fn is_test(g: &Graph, n: Ix) -> bool {
    g.flags(n).contains(NodeFlags::TEST)
}

fn live_file(g: &Graph, n: Ix) -> bool {
    n & SYMBOL_BIT == 0 && g.is_live(n) && g.kind(n) == NodeKind::File
}

/// Derive Tests edges and `TestsReaching` from the file-grain dependency
/// edges of `g`, over its components `comps` under
/// [`EdgeFilter::dependencies`], with the inline origins `inline` (files
/// not live in `g`, or test files there, are left out). Blocks run on
/// `pool`, one scratch per thread: 64 bytes per component in the masks and
/// 4 in the counts, so at most 68 bytes per component per thread, as for
/// reach.
pub fn tests_measure(
    g: &Graph,
    comps: &Components,
    inline: &InlineTests,
    pool: &rayon::ThreadPool,
) -> TestsMeasure {
    tests_measure_live(g, comps, inline, pool, &AtomicBool::new(false))
        .expect("no cancellation requested")
}

pub(crate) fn tests_measure_live(
    g: &Graph,
    comps: &Components,
    inline: &InlineTests,
    pool: &rayon::ThreadPool,
    cancel: &AtomicBool,
) -> Result<TestsMeasure> {
    let filter = EdgeFilter::dependencies();
    let k = comps.len();
    let mut direct: BTreeMap<(i64, i64), (Confidence, u32, NodeId, NodeId)> = BTreeMap::new();
    let mut add_direct = |src: NodeId, dst: NodeId, conf: Confidence, count: u32| {
        let v = direct
            .entry((src.as_i64(), dst.as_i64()))
            .or_insert((conf, 0, src, dst));
        v.0 = v.0.max(conf);
        v.1 = v.1.saturating_add(count);
    };
    // Inline origins by structure index.
    let mut origin = vec![false; g.structure_len()];
    for &f in &inline.files {
        if let Some(n) = g.ix(f)
            && live_file(g, n)
            && !is_test(g, n)
        {
            origin[n as usize] = true;
        }
    }
    for &(src, dst, kind, conf, count) in &inline.edges {
        let (Some(s), Some(d)) = (g.ix(src), g.ix(dst)) else {
            continue;
        };
        if s != d
            && origin[s as usize]
            && kind.is_dependency()
            && filter.accepts(kind, conf)
            && live_file(g, d)
            && !is_test(g, d)
        {
            add_direct(src, dst, conf, count);
        }
    }
    let mut cond: Vec<(u32, u32)> = Vec::new();
    for &s in comps.files() {
        crate::cold::check(cancel)?;
        let Some(cs) = comps.component(s) else {
            continue;
        };
        let test = is_test(g, s);
        for i in g.out.row(s) {
            let (d, kind, conf) = (g.out.target[i], g.out.kind[i], g.out.confidence[i]);
            if d == s || !kind.is_dependency() || !filter.accepts(kind, conf) || !live_file(g, d) {
                continue;
            }
            if test && !is_test(g, d) {
                add_direct(g.id(s), g.id(d), conf, g.out.count[i]);
            }
            if let Some(cd) = comps.component(d)
                && cd != cs
            {
                cond.push((cs, cd));
            }
        }
    }
    drop(add_direct);
    let edges = direct
        .into_values()
        .map(|(confidence, count, src, dst)| EdgeRow {
            src,
            dst,
            kind: EdgeKind::Tests,
            confidence,
            count,
        })
        .collect();

    // The condensation as rows of successors (lower numbers).
    cond.sort_unstable();
    cond.dedup();
    let mut off = vec![0u32; k + 1];
    for &(a, _) in &cond {
        off[a as usize + 1] += 1;
    }
    for i in 0..k {
        off[i + 1] += off[i];
    }
    let succ: Vec<u32> = cond.iter().map(|&(_, b)| b).collect();
    drop(cond);

    // Test origins (test files and inline origins) per component; the
    // sources are the components with any.
    let mut weight = vec![0u32; k];
    let (mut test_files, mut inline_files) = (0u64, 0u64);
    for c in 0..k as u32 {
        for f in comps.members(c) {
            if is_test(g, f) {
                weight[c as usize] += 1;
                test_files += 1;
            } else if origin[f as usize] {
                weight[c as usize] += 1;
                inline_files += 1;
            }
        }
    }
    let sources: Vec<u32> = (0..k as u32).filter(|&c| weight[c as usize] > 0).collect();
    let pivot = (0..k as u32)
        .max_by_key(|&c| (comps.size(c), std::cmp::Reverse(c)))
        .unwrap_or(0);
    let ctx = Ctx::new(&off, &succ, &weight, pivot);

    // One scratch per thread, not per block: thread `j` takes blocks `j`,
    // `j + t`, ... Its masks cover the components up to its highest source.
    let blocks: Vec<&[u32]> = sources.chunks(BLOCK).collect();
    let t = pool.current_num_threads().clamp(1, blocks.len().max(1));
    let mut acc = pool.install(|| {
        (0..t)
            .into_par_iter()
            .map(|j| {
                let mine = || blocks.iter().skip(j).step_by(t);
                let top = mine().filter_map(|b| b.last()).max().map_or(0, |&c| c + 1);
                let mut acc = vec![0u32; k];
                let mut s = Scratch::new(top as usize);
                for b in mine() {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    ctx.block(b, &mut s, &mut acc);
                }
                acc
            })
            .reduce_with(|mut a, b| {
                for (x, y) in a.iter_mut().zip(b) {
                    *x += y;
                }
                a
            })
            .unwrap_or_else(|| vec![0; k])
    });
    crate::cold::check(cancel)?;
    ctx.finish(&mut acc);

    let mut reaching = vec![0u32; g.structure_len()];
    for c in 0..k as u32 {
        for f in comps.members(c) {
            reaching[f as usize] = acc[c as usize] - u32::from(is_test(g, f));
        }
    }
    Ok(TestsMeasure {
        edges,
        reaching,
        test_files,
        inline_files,
    })
}

fn bit(set: &[u64], c: u32) -> bool {
    set[c as usize / 64] >> (c % 64) & 1 == 1
}

fn set_bit(set: &mut [u64], c: u32) {
    set[c as usize / 64] |= 1 << (c % 64);
}

/// The condensation, the test files per component and the pivot shortcut
/// (as in `atlas_graph::query::reach`): the largest component is the pivot
/// `P`, `X` is `P` and its ancestors. Every descendant of `P` is reached by
/// every test file in `X`, so a block drops the bits of its `X` sources on
/// the way into a descendant of `P`, and [`Ctx::finish`] adds the test
/// files of `X` to each descendant instead. Without it every block with a
/// source above a large cycle walks the whole graph below it.
struct Ctx<'a> {
    off: &'a [u32],
    succ: &'a [u32],
    weight: &'a [u32],
    /// One bit per component: in `X`.
    in_x: Vec<u64>,
    /// One bit per component: a descendant of the pivot, not the pivot.
    below: Vec<u64>,
    /// Test files in `X`.
    x_weight: u32,
}

/// One thread's working space: 64 bytes of masks per component up to its
/// highest source, one pending bit each, and the weight tables of a block.
struct Scratch {
    masks: Vec<[u64; WORDS]>,
    pending: Vec<u64>,
    table: Vec<[u32; 256]>,
}

impl Scratch {
    fn new(components: usize) -> Scratch {
        Scratch {
            masks: vec![[0; WORDS]; components],
            pending: vec![0; components.div_ceil(64)],
            table: vec![[0; 256]; WORDS * 8],
        }
    }
}

impl<'a> Ctx<'a> {
    fn new(off: &'a [u32], succ: &'a [u32], weight: &'a [u32], pivot: u32) -> Ctx<'a> {
        let k = weight.len();
        let row = |c: u32| &succ[off[c as usize] as usize..off[c as usize + 1] as usize];
        let words = k.div_ceil(64);
        let (mut in_x, mut below) = (vec![0u64; words], vec![0u64; words]);
        let mut x_weight = 0;
        if k > 0 {
            // Ancestors have higher numbers, so one pass upwards finds them...
            set_bit(&mut in_x, pivot);
            x_weight += weight[pivot as usize];
            for c in pivot + 1..k as u32 {
                if row(c).iter().any(|&d| bit(&in_x, d)) {
                    set_bit(&mut in_x, c);
                    x_weight += weight[c as usize];
                }
            }
            // ...and one pass downwards the descendants.
            for c in (0..=pivot).rev() {
                if c == pivot || bit(&below, c) {
                    for &d in row(c) {
                        set_bit(&mut below, d);
                    }
                }
            }
        }
        Ctx {
            off,
            succ,
            weight,
            in_x,
            below,
            x_weight,
        }
    }

    /// Add to `acc` the test files of the `block` sources (at most
    /// [`BLOCK`], ascending component numbers) that reach each component,
    /// own component included, `X` sources left out below the pivot.
    /// `s` is clean on entry and on return.
    fn block(&self, block: &[u32], s: &mut Scratch, acc: &mut [u32]) {
        let Some(&top) = block.last() else {
            return;
        };
        for (byte, t) in s.table.iter_mut().enumerate() {
            t[0] = 0;
            for v in 1..256usize {
                let i = byte * 8 + v.trailing_zeros() as usize;
                let w = block.get(i).map_or(0, |&c| self.weight[c as usize]);
                t[v] = t[v & (v - 1)] + w;
            }
        }
        let mut x_bits = [0u64; WORDS];
        for (i, &c) in block.iter().enumerate() {
            s.masks[c as usize][i / 64] |= 1 << (i % 64);
            set_bit(&mut s.pending, c);
            if bit(&self.in_x, c) {
                x_bits[i / 64] |= 1 << (i % 64);
            }
        }
        // Every dependency has a lower number than its dependant, so a scan
        // from the top down finds each component after all those that pass
        // bits to it.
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
                acc[c as usize] += sum;
                let mut x_free = m;
                let mut any_free = false;
                for w in 0..WORDS {
                    x_free[w] &= !x_bits[w];
                    any_free |= x_free[w] != 0;
                }
                for &d in
                    &self.succ[self.off[c as usize] as usize..self.off[c as usize + 1] as usize]
                {
                    let pass = if !bit(&self.below, d) {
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
                    set_bit(&mut s.pending, d);
                }
            }
        }
    }

    /// Add the test files of `X` to every descendant of the pivot, once,
    /// after every block.
    fn finish(&self, acc: &mut [u32]) {
        for (c, a) in acc.iter_mut().enumerate() {
            if bit(&self.below, c as u32) {
                *a += self.x_weight;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Components 0..6 numbered so that dependencies are lower: 5 -> 3,
    /// 4 -> 3, 3 -> 2, 3 -> 1, 2 -> 0, 1 -> 0 (a diamond below 3).
    fn graph() -> (Vec<u32>, Vec<u32>) {
        let rows: [&[u32]; 6] = [&[], &[0], &[0], &[1, 2], &[3], &[3]];
        let mut off = vec![0u32];
        let mut succ = Vec::new();
        for r in rows {
            succ.extend_from_slice(r);
            off.push(succ.len() as u32);
        }
        (off, succ)
    }

    /// Plain search from every source, for comparison.
    fn by_search(off: &[u32], succ: &[u32], weight: &[u32]) -> Vec<u32> {
        let k = weight.len();
        let mut acc = vec![0; k];
        for s in 0..k {
            let mut seen = vec![false; k];
            let mut stack = vec![s as u32];
            seen[s] = true;
            while let Some(c) = stack.pop() {
                acc[c as usize] += weight[s];
                for &d in &succ[off[c as usize] as usize..off[c as usize + 1] as usize] {
                    if !seen[d as usize] {
                        seen[d as usize] = true;
                        stack.push(d);
                    }
                }
            }
        }
        acc
    }

    fn run(weight: &[u32], pivot: u32, blocks: &[&[u32]]) -> Vec<u32> {
        let (off, succ) = graph();
        let ctx = Ctx::new(&off, &succ, weight, pivot);
        let mut s = Scratch::new(weight.len());
        let mut acc = vec![0; weight.len()];
        for b in blocks {
            ctx.block(b, &mut s, &mut acc);
        }
        assert!(s.masks.iter().all(|m| *m == [0; WORDS]), "masks left clean");
        assert!(s.pending.iter().all(|&p| p == 0), "nothing pending");
        ctx.finish(&mut acc);
        acc
    }

    #[test]
    fn blocks_and_the_pivot_shortcut_count_each_source_once() {
        let (off, succ) = graph();
        let weight = [0, 1, 0, 1, 2, 1];
        let want = by_search(&off, &succ, &weight);
        assert_eq!(want, [5, 5, 4, 4, 2, 1]);
        let sources = [1u32, 3, 4, 5];
        for pivot in 0..6 {
            assert_eq!(run(&weight, pivot, &[&sources]), want, "pivot {pivot}");
            let split: Vec<&[u32]> = sources.chunks(1).collect();
            assert_eq!(run(&weight, pivot, &split), want, "pivot {pivot}, split");
        }
    }
}
