//! Report builders for the two `atlas-app` examples that time the open
//! repository without a window (story 34 of `docs/plan/m2-interface.md`,
//! issue #476). `atlas-bench` does not depend on `atlas-app`, so the
//! examples (`open --report`, `live_update --report`) pass plain numbers to
//! these functions and write the JSON they return. The M2 gate reads the
//! reports by suite name: `open` and `live-update`.
//!
//! Both numbers leave out presenting a frame and creating the window; the
//! SDD 19 rows include them, so a Mac run in the app is the final word. The
//! reports say so in their notes. Reports hold counts and times only: never
//! paths, names or author data (decision 0015).

use anyhow::{Result, bail};

use crate::{Budget, Comparison, Context, Measurement, Report, Stats};

/// SDD 19: window to interactive map with an existing index, ms.
pub const WARM_START_MS: f64 = 1000.0;
/// SDD 19: save to map, ms.
pub const SAVE_TO_MAP_MS: f64 = 150.0;

/// One open as the session timed it (`OpenTiming`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpenTimes {
    pub first_plots_ms: f64,
    pub ready_ms: f64,
    /// Files the pipeline parsed: 0 on a warm start.
    pub parsed: u64,
}

/// Everything the `open` example measured.
#[derive(Debug, Clone, Default)]
pub struct OpenInput {
    pub repo_name: String,
    pub files: u64,
    /// Opened with the live index (`--links`).
    pub links: bool,
    /// The first open of the run, when the session said it was cold.
    pub cold: Option<OpenTimes>,
    /// The last open of the run, when the session said it was warm.
    pub warm: Option<OpenTimes>,
    /// Ms from the open until the connections were found and until they were
    /// measured, and the edges (`--links` only).
    pub links_ms: Option<f64>,
    pub measured_ms: Option<f64>,
    pub edges: Option<u64>,
    /// Peak resident memory of the whole example, MB (Linux).
    pub peak_rss_mb: Option<f64>,
}

/// The `open` report.
pub fn open_report(ctx: &Context, i: &OpenInput) -> Result<Report> {
    let mut r = ctx.new_report("open");
    r.params = serde_json::json!({
        "repo": i.repo_name,
        "files": i.files,
        "links": i.links,
        "has_cold": i.cold.is_some(),
        "has_warm": i.warm.is_some(),
    });
    let m =
        |id: &str, unit: &str, v: f64, b: Option<Budget>| Measurement::new(id, unit, v, b, None);
    let mut out = Vec::new();
    for (prefix, t, budget) in [("cold", i.cold, false), ("warm", i.warm, true)] {
        let Some(t) = t else { continue };
        out.push(m(
            &format!("{prefix}.first_plots_ms"),
            "ms",
            t.first_plots_ms,
            None,
        ));
        out.push(m(
            &format!("{prefix}.ready_ms"),
            "ms",
            t.ready_ms,
            budget.then(|| Budget {
                limit: WARM_START_MS,
                comparison: Comparison::Le,
                source: "SDD 19: window to interactive map under 1 s with an existing index".into(),
            }),
        ));
        out.push(m(
            &format!("{prefix}.parsed"),
            "count",
            t.parsed as f64,
            None,
        ));
    }
    if i.cold.is_none() && i.warm.is_none() {
        bail!("no open was timed");
    }
    for (id, v) in [("links_ms", i.links_ms), ("measured_ms", i.measured_ms)] {
        if let Some(v) = v {
            out.push(m(id, "ms", v, None));
        }
    }
    if let Some(e) = i.edges {
        out.push(m("edges", "count", e as f64, None));
    }
    if let Some(p) = i.peak_rss_mb {
        out.push(m("peak_rss_mb", "MB", p, None));
    }
    r.measurements = out;
    r.notes.push(
        "Headless: the session's own open timing, from `OpenRepo::open` to the first city and \
         to Ready. Creating the window and presenting a frame are not in it; the SDD 19 row \
         counts them, so the app on the M1 Mac has the last word. The warm figure is the last \
         open of the run and counts only when it parsed no file. `peak_rss_mb` is the peak \
         of the whole run (cold open included), Linux only."
            .into(),
    );
    r.notes.push(
        "`edges` here counts file-to-file connections in the live graph; the `index-links` \
         report counts every resolver edge, so the two numbers differ by design."
            .into(),
    );
    Ok(r)
}

/// Everything the `live_update` example measured. Times in ms, one per save.
#[derive(Debug, Clone, Default)]
pub struct LiveInput {
    pub repo_name: String,
    pub files: u64,
    pub links: bool,
    pub via_save: bool,
    pub save_to_map_ms: Vec<f64>,
    pub save_file_ms: Vec<f64>,
    pub watch_to_index_ms: Vec<f64>,
    pub index_ms: Vec<f64>,
    pub apply_ms: Vec<f64>,
}

/// The `live-update` report. The budgeted value is the 95th percentile of the
/// saves (nearest rank); the maximum is in the measurement's statistics.
pub fn live_update_report(ctx: &Context, i: &LiveInput) -> Result<Report> {
    let mut r = ctx.new_report("live-update");
    let mut totals = i.save_to_map_ms.clone();
    let Some(stats) = Stats::from_samples(&mut totals) else {
        bail!("no save was timed");
    };
    r.params = serde_json::json!({
        "repo": i.repo_name,
        "files": i.files,
        "links": i.links,
        "via_save": i.via_save,
        "saves": stats.count,
    });
    r.measurements.push(Measurement::new(
        "save_to_map_ms",
        "ms",
        stats.p95,
        Some(Budget {
            limit: SAVE_TO_MAP_MS,
            comparison: Comparison::Le,
            source: "SDD 19: save to map within 150 ms (95th percentile of the saves)".into(),
        }),
        Some(stats),
    ));
    for (id, v) in [
        ("save_file_ms", &i.save_file_ms),
        ("watch_to_index_ms", &i.watch_to_index_ms),
        ("index_ms", &i.index_ms),
        ("apply_ms", &i.apply_ms),
    ] {
        let mut v = v.clone();
        if let Some(s) = Stats::from_samples(&mut v) {
            r.measurements
                .push(Measurement::new(id, "ms", s.p95, None, Some(s)));
        }
    }
    r.notes.push(
        "Headless: from the save to the change applied by a stand-in main thread, with the real \
         watcher. Presenting the frame needs a window and is not in it; the SDD 19 row counts \
         it, so the app on the M1 Mac has the last word. The value is the 95th percentile; the \
         maximum is in the statistics."
            .into(),
    );
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Verdict;

    fn t(ready: f64, parsed: u64) -> OpenTimes {
        OpenTimes {
            first_plots_ms: ready / 2.0,
            ready_ms: ready,
            parsed,
        }
    }

    fn get<'a>(r: &'a Report, id: &str) -> &'a Measurement {
        r.measurements.iter().find(|m| m.id == id).unwrap()
    }

    #[test]
    fn warm_ready_is_judged_against_one_second_and_cold_is_not() {
        let ctx = Context::new("test").unwrap();
        let mut i = OpenInput {
            repo_name: "demo".into(),
            files: 12,
            cold: Some(t(9000.0, 12)),
            warm: Some(t(1000.0, 0)),
            ..OpenInput::default()
        };
        let r = open_report(&ctx, &i).unwrap();
        assert_eq!(get(&r, "warm.ready_ms").verdict, Verdict::Pass);
        assert_eq!(get(&r, "cold.ready_ms").verdict, Verdict::NoBudget);
        assert_eq!(get(&r, "warm.parsed").value, 0.0);
        i.warm = Some(t(1000.1, 0));
        let r = open_report(&ctx, &i).unwrap();
        assert_eq!(get(&r, "warm.ready_ms").verdict, Verdict::Fail);
        assert!(r.to_json().is_ok());
    }

    #[test]
    fn the_open_report_says_what_edges_counts() {
        let ctx = Context::new("test").unwrap();
        let i = OpenInput {
            repo_name: "demo".into(),
            cold: Some(t(9000.0, 12)),
            edges: Some(5),
            links: true,
            ..OpenInput::default()
        };
        let r = open_report(&ctx, &i).unwrap();
        assert!(
            r.notes.iter().any(|n| n.contains("`edges`")
                && n.contains("file-to-file")
                && n.contains("index-links")),
            "{:?}",
            r.notes
        );
        assert_eq!(r.params["links"], true);
        let r = open_report(&ctx, &OpenInput { links: false, ..i }).unwrap();
        assert_eq!(r.params["links"], false);
    }

    #[test]
    fn an_open_report_needs_at_least_one_open() {
        let ctx = Context::new("test").unwrap();
        assert!(open_report(&ctx, &OpenInput::default()).is_err());
    }

    #[test]
    fn save_to_map_value_is_the_p95_and_the_max_is_kept() {
        let ctx = Context::new("test").unwrap();
        let mut i = LiveInput {
            repo_name: "demo".into(),
            files: 12,
            links: true,
            save_to_map_ms: (1..=20).map(f64::from).collect(),
            ..LiveInput::default()
        };
        let r = live_update_report(&ctx, &i).unwrap();
        let m = get(&r, "save_to_map_ms");
        assert_eq!(m.value, 19.0);
        assert_eq!(m.stats.as_ref().unwrap().max, 20.0);
        assert_eq!(m.verdict, Verdict::Pass);
        assert_eq!(r.params["links"], true);
        i.save_to_map_ms = vec![10.0, 200.0];
        let r = live_update_report(&ctx, &i).unwrap();
        assert_eq!(get(&r, "save_to_map_ms").verdict, Verdict::Fail);
        i.save_to_map_ms.clear();
        assert!(live_update_report(&ctx, &i).is_err());
    }
}
