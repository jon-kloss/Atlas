//! Compressed sparse rows.

use atlas_core::{Confidence, EdgeKind, NodeId};

use super::nodes::Ix;

/// One edge as read from the store, endpoints already indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdgeIx {
    pub src: Ix,
    pub dst: Ix,
    pub kind: EdgeKind,
    pub confidence: Confidence,
    pub count: u32,
}

/// One row entry: the other end, kind, confidence and count.
pub(crate) type Entry = (Ix, EdgeKind, Confidence, u32);

/// Edges of node `n` are `target[offsets[n]..offsets[n+1]]` and the parallel
/// columns, ordered by (target id, kind).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Csr {
    pub offsets: Vec<u32>,
    pub target: Vec<Ix>,
    pub kind: Vec<EdgeKind>,
    pub confidence: Vec<Confidence>,
    pub count: Vec<u32>,
}

impl Csr {
    /// The edges of `n` as a range into the columns.
    pub fn row(&self, n: Ix) -> std::ops::Range<usize> {
        match (
            self.offsets.get(n as usize),
            self.offsets.get(n as usize + 1),
        ) {
            (Some(&a), Some(&b)) => a as usize..b as usize,
            _ => 0..0,
        }
    }

    pub fn len(&self) -> usize {
        self.target.len()
    }

    pub fn is_empty(&self) -> bool {
        self.target.is_empty()
    }

    /// Rows for `nodes` nodes, no edges.
    pub fn empty(nodes: usize) -> Csr {
        Csr {
            offsets: vec![0; nodes + 1],
            ..Csr::default()
        }
    }

    /// Build the forward (`by_src`) or backward CSR over `nodes` rows.
    /// `id_of` gives the id used to order a row's targets.
    pub fn build(
        nodes: usize,
        edges: &[EdgeIx],
        by_src: bool,
        id_of: impl Fn(Ix) -> NodeId,
    ) -> Csr {
        let row_of = |e: &EdgeIx| if by_src { e.src } else { e.dst };
        let other = |e: &EdgeIx| if by_src { e.dst } else { e.src };
        let mut offsets = vec![0u32; nodes + 1];
        for e in edges {
            offsets[row_of(e) as usize + 1] += 1;
        }
        for i in 0..nodes {
            offsets[i + 1] += offsets[i];
        }
        let m = edges.len();
        let mut cursor = offsets.clone();
        let mut order = vec![0u32; m];
        for (i, e) in edges.iter().enumerate() {
            let c = &mut cursor[row_of(e) as usize];
            order[*c as usize] = i as u32;
            *c += 1;
        }
        for r in 0..nodes {
            let (a, b) = (offsets[r] as usize, offsets[r + 1] as usize);
            if b - a > 1 {
                order[a..b].sort_unstable_by_key(|&i| {
                    let e = &edges[i as usize];
                    (id_of(other(e)).as_i64(), e.kind)
                });
            }
        }
        let mut csr = Csr {
            offsets,
            target: Vec::with_capacity(m),
            kind: Vec::with_capacity(m),
            confidence: Vec::with_capacity(m),
            count: Vec::with_capacity(m),
        };
        for &i in &order {
            let e = &edges[i as usize];
            csr.target.push(other(e));
            csr.kind.push(e.kind);
            csr.confidence.push(e.confidence);
            csr.count.push(e.count);
        }
        csr
    }

    /// Drop every edge that touches a node for which `dead` is true, and
    /// make sure there are `nodes` rows.
    pub fn retain_live(&mut self, nodes: usize, dead: impl Fn(Ix) -> bool) {
        let mut out = Csr {
            offsets: Vec::with_capacity(nodes + 1),
            ..Csr::default()
        };
        out.offsets.push(0);
        for n in 0..nodes {
            if !dead(n as Ix) {
                for i in self.row(n as Ix) {
                    if !dead(self.target[i]) {
                        out.target.push(self.target[i]);
                        out.kind.push(self.kind[i]);
                        out.confidence.push(self.confidence[i]);
                        out.count.push(self.count[i]);
                    }
                }
            }
            out.offsets.push(out.target.len() as u32);
        }
        *self = out;
    }

    /// Replace whole rows. `rows` is sorted by row with no row twice, each
    /// row's entries `(other end, kind, confidence, count)` already in row
    /// order.
    ///
    /// In place: the runs of untouched entries between replaced rows move by
    /// the size change before them (a run that does not move is not
    /// touched), then the new rows are written. Runs moving left go in
    /// ascending order and runs moving right in descending order; a run
    /// moving right always lands before any run moving left after it, so
    /// the two kinds never overlap. When the columns grow they reserve a
    /// little more than needed (1/64), so most saves do not reallocate.
    pub(crate) fn replace_rows(&mut self, rows: &[(Ix, Vec<Entry>)]) {
        if rows.is_empty() {
            return;
        }
        let old: Vec<std::ops::Range<usize>> = rows.iter().map(|(r, _)| self.row(*r)).collect();
        let len = self.len();
        // Run k is the untouched entries after replaced row k (run 0 is
        // before the first, so it never moves): (start, end, shift).
        let mut runs: Vec<(usize, usize, i64)> = Vec::with_capacity(rows.len());
        let mut shift = 0i64;
        for (k, ((_, new), range)) in rows.iter().zip(&old).enumerate() {
            shift += new.len() as i64 - range.len() as i64;
            let end = old.get(k + 1).map_or(len, |r| r.start);
            runs.push((range.end, end, shift));
        }
        let new_len = (len as i64 + shift) as usize;
        if new_len > len {
            let more = (new_len - len).max(len / 64);
            self.target.reserve_exact(more);
            self.kind.reserve_exact(more);
            self.confidence.reserve_exact(more);
            self.count.reserve_exact(more);
            self.target.resize(new_len, 0);
            self.kind.resize(new_len, EdgeKind::Imports);
            self.confidence.resize(new_len, Confidence::Possible);
            self.count.resize(new_len, 0);
        }
        let mut move_run = |&(a, b, d): &(usize, usize, i64)| {
            if d != 0 && a < b {
                let to = (a as i64 + d) as usize;
                self.target.copy_within(a..b, to);
                self.kind.copy_within(a..b, to);
                self.confidence.copy_within(a..b, to);
                self.count.copy_within(a..b, to);
            }
        };
        runs.iter().filter(|r| r.2 < 0).for_each(&mut move_run);
        runs.iter()
            .rev()
            .filter(|r| r.2 > 0)
            .for_each(&mut move_run);
        // Write the new rows where they now start.
        let mut before = 0i64;
        for ((_, new), range) in rows.iter().zip(&old) {
            let at = (range.start as i64 + before) as usize;
            for (j, &(t, k, c, n)) in new.iter().enumerate() {
                self.target[at + j] = t;
                self.kind[at + j] = k;
                self.confidence[at + j] = c;
                self.count[at + j] = n;
            }
            before += new.len() as i64 - range.len() as i64;
        }
        if new_len < len {
            self.target.truncate(new_len);
            self.kind.truncate(new_len);
            self.confidence.truncate(new_len);
            self.count.truncate(new_len);
        }
        // Offsets: rows up to and including a replaced row `r` start where
        // they did plus the change so far; the change of `r` applies from
        // `r + 1`.
        let mut delta = 0i64;
        let mut from = 0usize;
        for ((r, new), range) in rows.iter().zip(&old) {
            let r = *r as usize;
            if delta != 0 {
                for o in &mut self.offsets[from..=r] {
                    *o = (i64::from(*o) + delta) as u32;
                }
            }
            delta += new.len() as i64 - range.len() as i64;
            from = r + 1;
        }
        if delta != 0 {
            for o in &mut self.offsets[from..] {
                *o = (i64::from(*o) + delta) as u32;
            }
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.offsets.len() * 4
            + self.target.len() * 4
            + self.kind.len()
            + self.confidence.len()
            + self.count.len() * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(mut x: u64) -> u64 {
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x ^ (x >> 31)
    }

    fn rows_of(c: &Csr, nodes: usize) -> Vec<Vec<Entry>> {
        (0..nodes as Ix)
            .map(|n| {
                c.row(n)
                    .map(|i| (c.target[i], c.kind[i], c.confidence[i], c.count[i]))
                    .collect()
            })
            .collect()
    }

    fn from_rows(rows: &[Vec<Entry>]) -> Csr {
        let mut c = Csr::empty(0);
        for r in rows {
            for &(t, k, cf, n) in r {
                c.target.push(t);
                c.kind.push(k);
                c.confidence.push(cf);
                c.count.push(n);
            }
            c.offsets.push(c.target.len() as u32);
        }
        c
    }

    #[test]
    fn replace_rows_equals_a_rebuild() {
        let nodes = 40;
        let entry = |x: u64| {
            (
                (x % 40) as Ix,
                EdgeKind::ALL[(x >> 8) as usize % 4],
                Confidence::ALL[(x >> 12) as usize % 4],
                (x >> 16) as u32 % 9,
            )
        };
        let mut seed = 7u64;
        let mut want: Vec<Vec<Entry>> = (0..nodes)
            .map(|i| (0..mix(i) % 6).map(|j| entry(mix(i << 8 ^ j))).collect())
            .collect();
        let mut c = from_rows(&want);
        for _ in 0..500 {
            seed = mix(seed);
            let mut picked: Vec<Ix> = (0..1 + seed % 6)
                .map(|j| (mix(seed ^ j) % nodes) as Ix)
                .collect();
            picked.sort_unstable();
            picked.dedup();
            let rows: Vec<(Ix, Vec<Entry>)> = picked
                .iter()
                .map(|&r| {
                    let n = mix(seed ^ u64::from(r) << 20) % 9;
                    (r, (0..n).map(|j| entry(mix(seed ^ j ^ 0xabc))).collect())
                })
                .collect();
            for (r, v) in &rows {
                want[*r as usize] = v.clone();
            }
            c.replace_rows(&rows);
            assert_eq!(c, from_rows(&want));
            assert_eq!(rows_of(&c, nodes as usize), want);
        }
    }
}
