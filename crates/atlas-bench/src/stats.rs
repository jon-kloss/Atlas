//! Statistics helpers.

use serde::{Deserialize, Serialize};

/// Summary of a set of samples. All values are in the samples' own unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub count: usize,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
    pub min: f64,
}

impl Stats {
    /// Computes statistics from `samples`, sorting them in place.
    ///
    /// Percentiles use the **nearest-rank** method: for `n` sorted samples and
    /// percentile `p`, the rank is `ceil(p / 100 * n)` (1-based, at least 1) and
    /// the result is the sample at that rank. The result is always one of the
    /// samples; nothing is interpolated. With one sample every percentile is
    /// that sample.
    ///
    /// Returns `None` for an empty slice or if any sample is NaN.
    pub fn from_samples(samples: &mut [f64]) -> Option<Self> {
        if samples.is_empty() || samples.iter().any(|s| s.is_nan()) {
            return None;
        }
        samples.sort_by(f64::total_cmp);
        let n = samples.len();
        let mean = samples.iter().sum::<f64>() / n as f64;
        Some(Self {
            count: n,
            mean,
            p50: nearest_rank(samples, 50),
            p95: nearest_rank(samples, 95),
            p99: nearest_rank(samples, 99),
            max: samples[n - 1],
            min: samples[0],
        })
    }
}

/// Nearest-rank percentile of already sorted, non-empty samples.
fn nearest_rank(sorted: &[f64], percent: usize) -> f64 {
    let n = sorted.len();
    // ceil(percent * n / 100) in integers, to avoid float rounding.
    let rank = (percent * n).div_ceil(100).max(1);
    sorted[rank - 1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_sample() {
        let mut s = [7.5];
        let st = Stats::from_samples(&mut s).unwrap();
        assert_eq!(st.count, 1);
        for v in [st.mean, st.p50, st.p95, st.p99, st.max, st.min] {
            assert_eq!(v, 7.5);
        }
    }

    #[test]
    fn one_to_ten_hand_computed() {
        // Unsorted on purpose. n = 10: p50 rank 5, p95 rank ceil(9.5) = 10, p99 rank 10.
        let mut s = [10.0, 1.0, 5.0, 3.0, 8.0, 2.0, 9.0, 4.0, 7.0, 6.0];
        let st = Stats::from_samples(&mut s).unwrap();
        assert_eq!(st.count, 10);
        assert_eq!(st.mean, 5.5);
        assert_eq!(st.p50, 5.0);
        assert_eq!(st.p95, 10.0);
        assert_eq!(st.p99, 10.0);
        assert_eq!(st.max, 10.0);
        assert_eq!(st.min, 1.0);
    }

    #[test]
    fn one_to_hundred_hand_computed() {
        // n = 100: ranks are exactly 50, 95 and 99.
        let mut s: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        let st = Stats::from_samples(&mut s).unwrap();
        assert_eq!(st.p50, 50.0);
        assert_eq!(st.p95, 95.0);
        assert_eq!(st.p99, 99.0);
        assert_eq!(st.mean, 50.5);
    }

    #[test]
    fn small_set_with_outlier() {
        // n = 5: p50 rank 3, p95 rank 5, p99 rank 5.
        let mut s = [1.0, 2.0, 3.0, 4.0, 100.0];
        let st = Stats::from_samples(&mut s).unwrap();
        assert_eq!(st.p50, 3.0);
        assert_eq!(st.p95, 100.0);
        assert_eq!(st.mean, 22.0);
    }

    #[test]
    fn rejects_empty_and_nan() {
        assert!(Stats::from_samples(&mut []).is_none());
        assert!(Stats::from_samples(&mut [1.0, f64::NAN]).is_none());
    }
}
