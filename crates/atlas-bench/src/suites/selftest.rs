//! `selftest`: proves the harness works. Times a fixed CPU loop, exercises
//! [`Stats`], and produces a valid report. CI runs it; it never fails on timing.

use std::hint::black_box;
use std::time::Instant;

use anyhow::Result;

use crate::{Budget, Comparison, Context, Measurement, Report, Stats, Suite};

pub struct SelfTest;

const ROUNDS: usize = 50;
const ITERATIONS: u64 = 200_000;

/// Fixed integer workload (xorshift); the result is returned so it is not optimised away.
fn workload() -> u64 {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut acc = 0u64;
    for _ in 0..ITERATIONS {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        acc = acc.wrapping_add(x);
    }
    acc
}

impl Suite for SelfTest {
    fn name(&self) -> &'static str {
        "selftest"
    }

    fn run(&self, ctx: &Context) -> Result<Report> {
        let mut report = ctx.new_report(self.name());
        report.params = serde_json::json!({ "rounds": ROUNDS, "iterations": ITERATIONS });

        let mut samples_ms = Vec::with_capacity(ROUNDS);
        let mut checksum = 0u64;
        for _ in 0..ROUNDS {
            let start = Instant::now();
            checksum = checksum.wrapping_add(black_box(workload()));
            samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        let stats = Stats::from_samples(&mut samples_ms)
            .ok_or_else(|| anyhow::anyhow!("no samples collected"))?;

        // Deliberately generous budget: it exists to exercise the Pass path, not to gate.
        report.measurements.push(Measurement::new(
            "cpu-loop-p95",
            "ms",
            stats.p95,
            Some(Budget {
                limit: 1000.0,
                comparison: Comparison::Le,
                source: "selftest (not an SDD budget)".into(),
            }),
            Some(stats),
        ));
        // Deterministic across runs and hosts; a changed value means the workload changed.
        report.measurements.push(Measurement::new(
            "checksum-low-bits",
            "count",
            (checksum & 0xFFFF) as f64,
            None,
            None,
        ));
        report
            .notes
            .push("Harness self-test. Timings are not gate numbers.".into());
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    #[test]
    fn produces_valid_report() {
        let ctx = Context::new("test").unwrap();
        let r = SelfTest.run(&ctx).unwrap();
        assert_eq!(r.suite, "selftest");
        assert_eq!(r.measurements.len(), 2);
        assert_eq!(r.measurements[0].stats.as_ref().unwrap().count, ROUNDS);
        assert_eq!(r.measurements[1].verdict, Verdict::NoBudget);
    }

    #[test]
    fn workload_is_deterministic() {
        assert_eq!(workload(), workload());
    }
}
