//! The ribbon cap (SDD 6.3, 19): past the cap, the weakest highways merge
//! upward into their parents' highway until the cap holds.
//!
//! It works in rounds. Each round takes the pairs past the cap, weakest
//! first (smallest count, then smallest pair key, so the result is fixed),
//! and lifts all of them one level at once; pairs that land on the same
//! parent pair add up there, so many weak module highways become one
//! district highway that can then outrank single strong ones. Lifting one
//! at a time would not do that: a freshly lifted pair holds only its own
//! small count, so it would be the weakest again at once and climb until it
//! is dropped. A round can leave fewer than the cap.
//!
//! A pair that has merged upward is closed: a later merge that lands on it
//! passes through to the next pair up, so every edge of a closed pair ends
//! in the same place. A pair whose ends meet when lifted (both in one
//! parent), or that has no parent left, is dropped and counted.

use std::collections::HashSet;
use std::hash::BuildHasherDefault;

use super::{Drop, FxHasher, FxMap};

/// What the cap kept and what it did.
pub(super) struct Outcome {
    /// Kept pairs and their counts; at most the cap.
    pub kept: FxMap<u64, u64>,
    /// Pairs merged upward (each time a pair is lifted into another).
    pub merged: u32,
    /// Pairs whose ends met when lifted (both in one parent), and their
    /// count.
    pub met_pairs: u32,
    pub met: u64,
    /// Pairs with no parent left to lift to, and their count.
    pub top_pairs: u32,
    pub top: u64,
}

/// Merges the weakest pairs of `totals` upward with `lift` until at most
/// `cap` remain.
pub(super) fn cap(
    totals: FxMap<u64, u64>,
    cap: usize,
    lift: impl Fn(u64) -> Result<u64, Drop>,
) -> Outcome {
    let mut out = Outcome {
        kept: totals,
        merged: 0,
        met_pairs: 0,
        met: 0,
        top_pairs: 0,
        top: 0,
    };
    let mut closed: HashSet<u64, BuildHasherDefault<FxHasher>> = HashSet::default();
    while out.kept.len() > cap {
        // The weakest past the cap. Keys are unique, so (count, key) is a
        // strict order and the set is the same whatever the map's order;
        // within the set, order does not change the sums.
        let mut order: Vec<(u64, u64)> = out.kept.iter().map(|(&k, &c)| (c, k)).collect();
        let excess = order.len() - cap;
        if cap > 0 {
            order.select_nth_unstable(excess - 1);
        }
        let weak = &order[..excess];
        for &(_, k) in weak {
            out.kept.remove(&k);
            closed.insert(k);
        }
        for &(c, k) in weak {
            let mut target = lift(k);
            loop {
                match target {
                    Err(Drop::Met) => {
                        out.met_pairs += 1;
                        out.met += c;
                        break;
                    }
                    Err(Drop::Top) => {
                        out.top_pairs += 1;
                        out.top += c;
                        break;
                    }
                    Ok(t) if closed.contains(&t) => target = lift(t),
                    Ok(t) => {
                        *out.kept.entry(t).or_insert(0) += c;
                        out.merged += 1;
                        break;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: &[(u64, u64)]) -> FxMap<u64, u64> {
        v.iter().copied().collect()
    }

    #[test]
    fn under_the_cap_nothing_moves() {
        let o = cap(map(&[(1, 5), (2, 7)]), 2, |_| Err(Drop::Top));
        assert_eq!(o.kept.len(), 2);
        assert_eq!((o.merged, o.met_pairs, o.top_pairs), (0, 0, 0));
    }

    #[test]
    fn weakest_merges_into_its_parent_pair() {
        // 10 and 11 lift to 100; 100 is a pair of its own.
        let lift = |k| match k {
            10 | 11 => Ok(100),
            _ => Err(Drop::Top),
        };
        let o = cap(map(&[(10, 1), (11, 2), (100, 50), (5, 40)]), 2, lift);
        assert_eq!(o.kept.len(), 2);
        assert_eq!(o.kept.get(&100), Some(&53));
        assert_eq!(o.kept.get(&5), Some(&40));
        assert_eq!((o.merged, o.met_pairs, o.top_pairs), (2, 0, 0));
    }

    #[test]
    fn a_closed_pair_passes_merges_through() {
        // 1 -> 2 -> 3. The weakest is 2 (count 1), closed into 3; then 1
        // (count 2) lands on closed 2 and passes on to 3.
        let lift = |k| match k {
            1 => Ok(2),
            2 => Ok(3),
            _ => Err(Drop::Top),
        };
        let o = cap(map(&[(1, 2), (2, 1), (3, 10)]), 1, lift);
        assert_eq!(o.kept.len(), 1);
        assert_eq!(o.kept.get(&3), Some(&13));
    }

    #[test]
    fn pairs_with_nowhere_to_go_are_dropped_and_counted() {
        let lift = |k| {
            if k == 1 {
                Err(Drop::Met)
            } else {
                Err(Drop::Top)
            }
        };
        let o = cap(map(&[(1, 3), (2, 4), (3, 5)]), 1, lift);
        assert_eq!(o.kept.len(), 1);
        assert_eq!(o.kept.get(&3), Some(&5));
        assert_eq!(o.merged, 0);
        assert_eq!((o.met_pairs, o.met, o.top_pairs, o.top), (1, 3, 1, 4));
    }

    #[test]
    fn ties_break_by_key() {
        let o = cap(map(&[(9, 1), (4, 1), (7, 1)]), 2, |_| Err(Drop::Top));
        assert!(!o.kept.contains_key(&4));
    }
}
