//! The ground grid of SDD 4.3: cells, plots, size buckets.

use crate::model::Measure;

/// One ground cell is one unit of length. Columns grow east, rows grow south.
pub type Cell = u32;

/// Number of size buckets (SDD 4.3).
pub const BUCKET_COUNT: usize = 8;

/// Upper bounds of buckets 0 to 6 in non-blank, non-comment lines. Bucket 7 is
/// everything above the last bound.
pub const LINE_BOUNDS: [u32; 7] = [25, 50, 100, 200, 400, 800, 1_600];

/// Upper bounds of buckets 0 to 6 in bytes, for assets (4 KB .. 16 MB).
pub const ASSET_BOUNDS: [u64; 7] = [
    4 << 10,
    16 << 10,
    64 << 10,
    256 << 10,
    1 << 20,
    4 << 20,
    16 << 20,
];

/// A size bucket, 0 to 7. Its plot is a square of `bucket + 1` cells a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Bucket(pub u8);

impl Bucket {
    /// Side of the plot in cells: 1 for bucket 0 up to 8 for bucket 7.
    pub fn side(self) -> u32 {
        u32::from(self.0) + 1
    }

    /// Bucket of a text file by line count. This is the raw bucket; the 15%
    /// hysteresis of SDD 4.3 belongs to the rules for change (M1).
    pub fn from_lines(lines: u32) -> Bucket {
        let i = LINE_BOUNDS.iter().position(|&b| lines <= b);
        Bucket(i.unwrap_or(7) as u8)
    }

    /// Bucket of a file with the 15% hysteresis of SDD 4.3, given the bucket
    /// it was in before (`None` for a file never seen: the raw bucket).
    ///
    /// Grows to the highest bucket `k` whose lower boundary (the upper bound
    /// of bucket `k - 1`) the value passes by more than 15%; shrinks to the
    /// lowest bucket `k` whose upper bound the value is more than 15% below;
    /// otherwise stays. Integer maths, widened to `u64`.
    pub fn next(prev: Option<Bucket>, measure: Measure) -> Bucket {
        let (value, raw) = match measure {
            Measure::Lines(n) => (u64::from(n), Bucket::from_lines(n)),
            Measure::AssetBytes(n) => (n, Bucket::from_asset_bytes(n)),
        };
        let Some(prev) = prev else { return raw };
        let bound = |k: usize| -> u64 {
            match measure {
                Measure::Lines(_) => u64::from(LINE_BOUNDS[k]),
                Measure::AssetBytes(_) => ASSET_BOUNDS[k],
            }
        };
        let b = usize::from(prev.0).min(BUCKET_COUNT - 1);
        let value = u128::from(value) * 100;
        if let Some(k) = (b + 1..BUCKET_COUNT)
            .rev()
            .find(|&k| value > u128::from(bound(k - 1)) * 115)
        {
            return Bucket(k as u8);
        }
        if let Some(k) = (0..b).find(|&k| value < u128::from(bound(k)) * 85) {
            return Bucket(k as u8);
        }
        Bucket(b as u8)
    }

    /// Bucket of an asset by size in bytes.
    pub fn from_asset_bytes(bytes: u64) -> Bucket {
        let i = ASSET_BOUNDS.iter().position(|&b| bytes <= b);
        Bucket(i.unwrap_or(7) as u8)
    }
}

/// A square plot of whole cells. `side` is 1 to 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plot {
    pub col: Cell,
    pub row: Cell,
    pub side: u8,
}

impl Plot {
    pub fn rect(self) -> Rect {
        Rect {
            col: self.col,
            row: self.row,
            w: u32::from(self.side),
            h: u32::from(self.side),
        }
    }
}

/// A rectangle of whole cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub col: Cell,
    pub row: Cell,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn area(self) -> u64 {
        u64::from(self.w) * u64::from(self.h)
    }

    /// The rectangle one cell inside every edge: where the contents live.
    /// Empty (zero size) if the rectangle is smaller than 3 cells either way.
    pub fn inner(self) -> Rect {
        Rect {
            col: self.col + 1,
            row: self.row + 1,
            w: self.w.saturating_sub(2),
            h: self.h.saturating_sub(2),
        }
    }

    pub fn contains(self, other: Rect) -> bool {
        other.col >= self.col
            && other.row >= self.row
            && u64::from(other.col) + u64::from(other.w) <= u64::from(self.col) + u64::from(self.w)
            && u64::from(other.row) + u64::from(other.h) <= u64::from(self.row) + u64::from(self.h)
    }

    pub fn overlaps(self, other: Rect) -> bool {
        u64::from(self.col) < u64::from(other.col) + u64::from(other.w)
            && u64::from(other.col) < u64::from(self.col) + u64::from(self.w)
            && u64::from(self.row) < u64::from(other.row) + u64::from(other.h)
            && u64::from(other.row) < u64::from(self.row) + u64::from(self.h)
    }
}

/// Smallest `r` with `r * r >= n`. Integer only, so identical on every system.
pub fn ceil_sqrt(n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    // Newton from above on integers.
    let mut x = n;
    let mut y = x.div_ceil(2).max(1);
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    // x is floor(sqrt(n)).
    if x * x == n { x } else { x + 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_table_matches_sdd() {
        let cases = [
            (0, 0),
            (25, 0),
            (26, 1),
            (50, 1),
            (51, 2),
            (100, 2),
            (101, 3),
            (200, 3),
            (201, 4),
            (400, 4),
            (401, 5),
            (800, 5),
            (801, 6),
            (1_600, 6),
            (1_601, 7),
            (u32::MAX, 7),
        ];
        for (lines, bucket) in cases {
            assert_eq!(Bucket::from_lines(lines), Bucket(bucket), "{lines} lines");
        }
        for b in 0..8u8 {
            assert_eq!(Bucket(b).side(), u32::from(b) + 1);
        }
    }

    #[test]
    fn asset_buckets_match_sdd() {
        assert_eq!(Bucket::from_asset_bytes(4 << 10), Bucket(0));
        assert_eq!(Bucket::from_asset_bytes((4 << 10) + 1), Bucket(1));
        assert_eq!(Bucket::from_asset_bytes(16 << 10), Bucket(1));
        assert_eq!(Bucket::from_asset_bytes(1 << 20), Bucket(4));
        assert_eq!(Bucket::from_asset_bytes(16 << 20), Bucket(6));
        assert_eq!(Bucket::from_asset_bytes((16 << 20) + 1), Bucket(7));
    }

    fn lines(prev: u8, v: u32) -> u8 {
        Bucket::next(Some(Bucket(prev)), Measure::Lines(v)).0
    }
    fn bytes(prev: u8, v: u64) -> u8 {
        Bucket::next(Some(Bucket(prev)), Measure::AssetBytes(v)).0
    }

    #[test]
    fn hysteresis_boundaries_lines() {
        // 25 x 1.15 = 28.75, 25 x 0.85 = 21.25.
        assert_eq!(lines(0, 28), 0);
        assert_eq!(lines(0, 29), 1);
        assert_eq!(lines(1, 22), 1);
        assert_eq!(lines(1, 21), 0);
        for k in 1..7usize {
            let bd = u64::from(LINE_BOUNDS[k - 1]);
            // Lowest value that is more than 15% past the lower boundary.
            let up = (bd * 115 / 100 + 1) as u32;
            assert_eq!(lines(k as u8 - 1, up - 1) as usize, k - 1, "stay below {k}");
            assert_eq!(lines(k as u8 - 1, up) as usize, k, "grow to {k}");
            // Highest value more than 15% below the bound of bucket k - 1.
            let down = ((bd * 85).div_ceil(100) - 1) as u32;
            assert_eq!(lines(k as u8, down + 1) as usize, k, "stay in {k}");
            assert_eq!(lines(k as u8, down) as usize, k - 1, "shrink to {}", k - 1);
        }
    }

    #[test]
    fn hysteresis_boundaries_bytes() {
        for k in 1..7usize {
            let bd = ASSET_BOUNDS[k - 1];
            let up = bd * 115 / 100 + 1;
            assert_eq!(bytes(k as u8 - 1, up - 1) as usize, k - 1);
            assert_eq!(bytes(k as u8 - 1, up) as usize, k);
            let down = (bd * 85).div_ceil(100) - 1;
            assert_eq!(bytes(k as u8, down + 1) as usize, k);
            assert_eq!(bytes(k as u8, down) as usize, k - 1);
        }
    }

    #[test]
    fn hysteresis_multi_bucket_jumps_and_edges() {
        // 1000 lines passes 800 x 1.15 = 920 but not 1,600 x 1.15.
        assert_eq!(lines(0, 1000), 6);
        assert_eq!(lines(7, 10), 0);
        assert_eq!(lines(0, u32::MAX), 7);
        assert_eq!(bytes(0, u64::MAX), 7);
        assert_eq!(lines(7, 1_700), 7);
        assert_eq!(Bucket::next(None, Measure::Lines(26)), Bucket(1));
        assert_eq!(Bucket::next(None, Measure::AssetBytes(5 << 10)), Bucket(1));
    }

    #[test]
    fn hysteresis_is_idempotent_for_random_values() {
        let mut s = 0x1234_5678_9ABC_DEF0u64;
        let mut rnd = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for _ in 0..20_000 {
            let prev = (rnd() % 8) as u8;
            let v = (rnd() % 3_000) as u32;
            let n = lines(prev, v);
            assert_eq!(lines(n, v), n, "lines prev {prev} v {v}");
            let v = rnd() >> (rnd() % 50);
            let n = bytes(prev, v);
            assert_eq!(bytes(n, v), n, "bytes prev {prev} v {v}");
        }
    }

    #[test]
    fn ceil_sqrt_is_exact() {
        for n in 0..10_000u64 {
            let r = ceil_sqrt(n);
            assert!(r * r >= n);
            if r > 0 {
                assert!((r - 1) * (r - 1) < n, "n={n} r={r}");
            }
        }
        assert_eq!(ceil_sqrt(u64::from(u32::MAX) * 1000), 2_072_431);
    }

    #[test]
    fn rect_relations() {
        let r = Rect {
            col: 2,
            row: 2,
            w: 5,
            h: 4,
        };
        assert_eq!(
            r.inner(),
            Rect {
                col: 3,
                row: 3,
                w: 3,
                h: 2
            }
        );
        assert!(r.contains(r.inner()));
        assert!(!r.inner().contains(r));
        assert!(r.overlaps(Rect {
            col: 6,
            row: 5,
            w: 3,
            h: 3
        }));
        assert!(!r.overlaps(Rect {
            col: 7,
            row: 2,
            w: 3,
            h: 3
        }));
    }
}
