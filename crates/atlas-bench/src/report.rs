//! The report format shared by every suite.
//!
//! If a later suite needs a field this schema lacks, bump [`SCHEMA_VERSION`]
//! and say so in that story. Do not add free-form fields.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};

use crate::stats::Stats;

/// Version of the report schema.
///
/// 2 (#12): `Verdict::Inconclusive` and `Measurement::error`.
/// 3 (#228): `Report::render`, the render quality, device capabilities and
/// target memory of frame reports. Older reports read with `render` absent.
pub const SCHEMA_VERSION: u32 = 3;

/// One benchmark report: one suite on one host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub schema_version: u32,
    pub atlas_commit: String,
    pub suite: String,
    pub host_label: String,
    /// Start time, UTC, RFC 3339 (`2026-12-11T09:30:00Z`).
    pub started_utc: String,
    pub host: HostInfo,
    pub gpu: Option<GpuInfo>,
    /// Render quality in force, device capabilities and target memory (#228).
    /// Only frame, shell-frame and webmap-frame reports carry it; reports
    /// from before it read as `None`: the M0 path, quality unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderInfo>,
    /// Suite parameters (scale, seed, and so on).
    pub params: serde_json::Value,
    pub measurements: Vec<Measurement>,
    pub notes: Vec<String>,
}

/// Facts about the machine. Never contains a hostname or user name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInfo {
    pub os_name: String,
    pub os_version: String,
    pub kernel: String,
    pub arch: String,
    pub cpu_brand: String,
    pub physical_cores: Option<usize>,
    pub logical_cores: usize,
    pub memory_bytes: u64,
}

/// GPU and surface facts, as plain values so this crate does not need wgpu.
/// Suites that use a GPU fill it in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub device_type: String,
    pub backend: String,
    pub driver: String,
    pub driver_info: String,
    pub present_mode: String,
    pub surface_width: u32,
    pub surface_height: u32,
}

/// What the adapter offers, as plain values (`RenderCaps` of atlas-render).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapsInfo {
    pub hdr: bool,
    pub msaa4: bool,
    pub msaa4_ldr: bool,
}

/// The render quality a frame report was measured at (#228).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderInfo {
    /// Anti-aliasing in force after reduction to the device: `off` or
    /// `msaa4`, as the renderer names it.
    pub aa: String,
    /// Samples per pixel of the scene pass.
    pub samples: u32,
    /// The scene drew into an HDR target and was tone mapped.
    pub hdr: bool,
    pub caps: CapsInfo,
    /// Bytes of scene targets at the surface size, beyond the output.
    pub target_bytes: u64,
    /// Bloom in force: `off`, `half` or `full` (#114). Absent in reports
    /// written before #118.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bloom: Option<String>,
    /// The quality asked for (`--quality`), as a label like `quality_label`
    /// gives, when it differs from what is in force: the device reduced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reduced_from: Option<String>,
}

/// `hdr+msaa4`, `hdr`, `ldr+msaa4` or `ldr`: `ldr` is the M0 path without
/// anti-aliasing.
#[must_use]
pub fn quality_label(aa: &str, hdr: bool) -> String {
    let base = if hdr { "hdr" } else { "ldr" };
    if aa == "off" {
        base.to_string()
    } else {
        format!("{base}+{aa}")
    }
}

impl RenderInfo {
    /// The label of the quality in force.
    #[must_use]
    pub fn label(&self) -> String {
        quality_label(&self.aa, self.hdr)
    }
}

/// One measured value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    pub id: String,
    pub unit: String,
    pub value: f64,
    pub budget: Option<Budget>,
    pub stats: Option<Stats>,
    pub verdict: Verdict,
    /// Measurement error bound in the value's unit, when the method has one
    /// (input latency across two clocks, #12). Absent for exact values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<f64>,
}

/// How a value is compared with its limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Comparison {
    /// Passes when `value <= limit`.
    Le,
    /// Passes when `value >= limit`.
    Ge,
}

/// A budget for a measurement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub limit: f64,
    pub comparison: Comparison,
    /// The SDD section or decision the budget comes from.
    pub source: String,
}

impl Budget {
    /// Whether `value` meets this budget. NaN never does.
    pub fn is_met(&self, value: f64) -> bool {
        match self.comparison {
            Comparison::Le => value <= self.limit,
            Comparison::Ge => value >= self.limit,
        }
    }
}

/// Outcome of a measurement against its budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    NoBudget,
    /// The value is within its error bound of the limit, so neither pass nor
    /// fail can be claimed.
    Inconclusive,
}

impl Measurement {
    /// Builds a measurement; the verdict is derived from `budget`.
    pub fn new(
        id: &str,
        unit: &str,
        value: f64,
        budget: Option<Budget>,
        stats: Option<Stats>,
    ) -> Self {
        let verdict = match &budget {
            None => Verdict::NoBudget,
            Some(b) if b.is_met(value) => Verdict::Pass,
            Some(_) => Verdict::Fail,
        };
        Self {
            id: id.to_string(),
            unit: unit.to_string(),
            value,
            budget,
            stats,
            verdict,
            error: None,
        }
    }

    /// Builds a measurement whose value is only known to within `error`
    /// (same unit). With a budget, the verdict passes only when the value
    /// meets the limit even after adding the error in the unfavourable
    /// direction, fails only when it misses the limit even after taking the
    /// error off, and is [`Verdict::Inconclusive`] in between. A negative or
    /// NaN error is treated as unknown, which is never conclusive.
    pub fn with_error(
        id: &str,
        unit: &str,
        value: f64,
        error: f64,
        budget: Option<Budget>,
        stats: Option<Stats>,
    ) -> Self {
        let mut m = Self::new(id, unit, value, budget, stats);
        m.error = Some(error);
        if let Some(b) = &m.budget {
            m.verdict = verdict_with_error(b, value, error);
        }
        m
    }
}

/// Verdict of `value ± error` against `budget`; see [`Measurement::with_error`].
pub fn verdict_with_error(budget: &Budget, value: f64, error: f64) -> Verdict {
    if value.is_nan() {
        return Verdict::Fail;
    }
    if error.is_nan() || error < 0.0 {
        return Verdict::Inconclusive;
    }
    let (worst, best) = match budget.comparison {
        Comparison::Le => (value + error, value - error),
        Comparison::Ge => (value - error, value + error),
    };
    if budget.is_met(worst) {
        Verdict::Pass
    } else if !budget.is_met(best) {
        Verdict::Fail
    } else {
        Verdict::Inconclusive
    }
}

impl HostInfo {
    /// Collects host facts. Hostname and user name are never read.
    pub fn collect() -> Self {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, System};
        let unknown = || "unknown".to_string();
        let mut cpu_brand = unknown();
        let mut logical_cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let mut memory_bytes = 0;
        if let Ok(mut sys) = System::new() {
            // CPU details are only populated after an explicit refresh.
            sys.refresh_cpu_specifics(CpuRefreshKind::nothing());
            sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
            if let Some(cpu) = sys.cpus().first() {
                let brand = cpu.brand().trim();
                if !brand.is_empty() {
                    cpu_brand = brand.to_string();
                }
            }
            if !sys.cpus().is_empty() {
                logical_cores = sys.cpus().len();
            }
            memory_bytes = sys.total_memory();
        }
        Self {
            os_name: System::name().unwrap_or_else(|_| unknown()),
            os_version: System::long_os_version()
                .or_else(|_| System::os_version())
                .unwrap_or_else(|_| unknown()),
            kernel: System::kernel_version().unwrap_or_else(|_| unknown()),
            arch: System::cpu_arch(),
            cpu_brand,
            physical_cores: System::physical_core_count().ok(),
            logical_cores,
            memory_bytes,
        }
    }
}

impl Report {
    /// A report with host facts and start time filled in and no measurements.
    pub fn new(suite: &str, host_label: &str, atlas_commit: &str) -> Self {
        let (started_utc, clock_ok) = now_utc_rfc3339();
        let mut notes = Vec::new();
        if !clock_ok {
            notes.push("System clock is before 1970; started_utc is not real.".to_string());
        }
        Self {
            schema_version: SCHEMA_VERSION,
            atlas_commit: atlas_commit.to_string(),
            suite: suite.to_string(),
            host_label: host_label.to_string(),
            started_utc,
            host: HostInfo::collect(),
            gpu: None,
            render: None,
            params: serde_json::Value::Object(Default::default()),
            measurements: Vec::new(),
            notes,
        }
    }

    /// File name this report is stored under.
    pub fn file_name(&self) -> String {
        format!("{}-{}.json", self.host_label, self.suite)
    }

    /// Pretty-printed JSON with a stable key order (struct field order; the
    /// `params` object is sorted by key because `serde_json` maps are ordered).
    ///
    /// Fails if any measurement value or statistic is not finite, because JSON
    /// cannot represent it and the file would not read back.
    pub fn to_json(&self) -> Result<String> {
        for m in &self.measurements {
            let mut vals = vec![m.value];
            if let Some(st) = &m.stats {
                vals.extend([st.mean, st.p50, st.p95, st.p99, st.max, st.min]);
            }
            vals.extend(m.error);
            if vals.iter().any(|v| !v.is_finite()) {
                bail!("measurement {:?} has a non-finite value", m.id);
            }
        }
        let mut s = serde_json::to_string_pretty(self)?;
        s.push('\n');
        Ok(s)
    }

    /// Writes `<host_label>-<suite>.json` into `dir`, creating it if needed.
    /// Returns the path written.
    pub fn write(&self, dir: &Path) -> Result<PathBuf> {
        self.write_variant(dir, None)
    }

    /// Like [`Report::write`] with an optional `-<variant>` in the file name
    /// (`<label>-<suite>-<variant>.json`), so several runs of one suite on one
    /// host can sit side by side.
    pub fn write_variant(&self, dir: &Path, variant: Option<&str>) -> Result<PathBuf> {
        validate_host_label(&self.host_label)?;
        validate_name("suite name", &self.suite)?;
        let name = match variant {
            Some(v) => {
                validate_name("run id", v)?;
                format!("{}-{}-{}.json", self.host_label, self.suite, v)
            }
            None => self.file_name(),
        };
        std::fs::create_dir_all(dir)
            .with_context(|| format!("creating output folder {}", dir.display()))?;
        let path = dir.join(name);
        std::fs::write(&path, self.to_json()?)
            .with_context(|| format!("writing {}", path.display()))?;
        Ok(path)
    }
}

/// Creates `dir` and proves a file can be written in it, before a run starts,
/// so a bad `--out` costs nothing instead of a finished measurement (#46).
pub fn ensure_writable_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating output folder {}", dir.display()))?;
    let probe = dir.join(format!(".atlas-write-check-{}", std::process::id()));
    std::fs::write(&probe, b"")
        .with_context(|| format!("output folder {} is not writable", dir.display()))?;
    std::fs::remove_file(&probe).with_context(|| format!("removing {}", probe.display()))?;
    Ok(())
}

/// Checks a run id the same way as a suite name.
pub fn validate_run_id(id: &str) -> Result<()> {
    validate_name("run id", id)
}

/// Suite names go into file names, so they follow the same character rule.
fn validate_name(what: &str, name: &str) -> Result<()> {
    let ok = (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !ok {
        bail!(
            "invalid {what} {}: use 1 to 32 characters from a-z, 0-9 and '-'",
            echo(name)
        );
    }
    Ok(())
}

/// Checks a host label against `[a-z0-9-]{1,32}` (decision 0015).
pub fn validate_host_label(label: &str) -> Result<()> {
    let ok = (1..=32).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !ok {
        bail!(
            "invalid host label {}: use 1 to 32 characters from a-z, 0-9 and '-' \
             (a label you choose, never the real hostname)",
            echo(label)
        );
    }
    Ok(())
}

/// Longest part of a rejected value that an error message repeats.
const ECHO_MAX_CHARS: usize = 40;

/// Quotes a rejected value for an error message, cut to `ECHO_MAX_CHARS`
/// characters so that a huge input cannot flood the output. Control characters
/// are escaped by `Debug`, so the output can be longer than the cut in bytes.
fn echo(value: &str) -> String {
    match value.char_indices().nth(ECHO_MAX_CHARS) {
        None => format!("{value:?}"),
        Some((cut, _)) => format!(
            "{:?}... ({} characters in total)",
            &value[..cut],
            value.chars().count()
        ),
    }
}

/// Current UTC time as RFC 3339 with second precision, without a date crate.
/// A clock before 1970 yields the epoch and `Report::new` adds a note.
fn now_utc_rfc3339() -> (String, bool) {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => (format_utc(d.as_secs()), true),
        Err(_) => (format_utc(0), false),
    }
}

/// Formats Unix seconds as `YYYY-MM-DDTHH:MM:SSZ` (civil-from-days algorithm).
fn format_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writable_dir_is_created_and_left_clean() {
        let base = std::env::temp_dir().join(format!("atlas-ensure-{}", std::process::id()));
        let dir = base.join("a/b");
        ensure_writable_dir(&dir).unwrap();
        assert!(dir.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "probe removed");
        // A file where the folder should be is refused, naming the folder.
        let file = base.join("file");
        std::fs::write(&file, "x").unwrap();
        let e = ensure_writable_dir(&file.join("sub")).unwrap_err();
        assert!(format!("{e:#}").contains("file"), "{e:#}");
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn budget(limit: f64, comparison: Comparison) -> Budget {
        Budget {
            limit,
            comparison,
            source: "SDD 19".into(),
        }
    }

    #[test]
    fn verdicts() {
        let v = |val, b| Measurement::new("m", "ms", val, b, None).verdict;
        assert_eq!(v(4.0, Some(budget(4.0, Comparison::Le))), Verdict::Pass);
        assert_eq!(v(4.1, Some(budget(4.0, Comparison::Le))), Verdict::Fail);
        assert_eq!(v(60.0, Some(budget(60.0, Comparison::Ge))), Verdict::Pass);
        assert_eq!(v(59.9, Some(budget(60.0, Comparison::Ge))), Verdict::Fail);
        assert_eq!(v(1.0, None), Verdict::NoBudget);
        assert_eq!(
            v(f64::NAN, Some(budget(4.0, Comparison::Le))),
            Verdict::Fail
        );
    }

    #[test]
    fn comparison_serialises_lowercase() {
        let json = serde_json::to_string(&budget(1.0, Comparison::Le)).unwrap();
        assert!(json.contains(r#""comparison":"le""#), "{json}");
    }

    #[test]
    fn host_labels() {
        for ok in ["a", "m1-mac", "win-6700xt", "ci", &"a".repeat(32)] {
            assert!(validate_host_label(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Bad Label!",
            "UPPER",
            "under_score",
            "dot.dot",
            &"a".repeat(33),
        ] {
            assert!(validate_host_label(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn huge_host_label_error_is_short() {
        let label = "a".repeat(100_000);
        let msg = format!("{:#}", validate_host_label(&label).unwrap_err());
        assert!(msg.len() < 200, "{} bytes: {msg}", msg.len());
        assert!(msg.contains("(100000 characters in total)"), "{msg}");
    }

    #[test]
    fn huge_suite_name_error_is_short() {
        let r = Report::new(&"a".repeat(100_000), "lbl", "abc");
        let msg = format!("{:#}", r.write(&std::env::temp_dir()).unwrap_err());
        assert!(msg.len() < 200, "{} bytes: {msg}", msg.len());
        assert!(msg.contains("(100000 characters in total)"), "{msg}");
    }

    #[test]
    fn echo_boundary_is_exactly_forty_characters() {
        let exact = "a".repeat(40);
        let msg = format!("{:#}", validate_host_label(&exact).unwrap_err());
        assert!(msg.contains(&format!("\"{exact}\":")), "{msg}");
        assert!(!msg.contains("..."), "{msg}");

        let over = "a".repeat(41);
        let msg = format!("{:#}", validate_host_label(&over).unwrap_err());
        assert!(msg.contains(&format!("\"{}\"...", "a".repeat(40))), "{msg}");
        assert!(msg.contains("(41 characters in total)"), "{msg}");
    }

    #[test]
    fn control_characters_stay_bounded() {
        let label = "\u{1}".repeat(100_000);
        let msg = format!("{:#}", validate_host_label(&label).unwrap_err());
        assert!(msg.len() < 1024, "{} bytes", msg.len());
        assert!(msg.contains("(100000 characters in total)"), "{msg}");
    }

    #[test]
    fn short_invalid_label_is_echoed_in_full() {
        let msg = format!("{:#}", validate_host_label("Bad Label!").unwrap_err());
        assert!(msg.contains(r#"invalid host label "Bad Label!":"#), "{msg}");
        assert!(!msg.contains("..."), "{msg}");
    }

    #[test]
    fn long_multibyte_label_is_cut_on_a_character_boundary() {
        let label = "é".repeat(100);
        let msg = format!("{:#}", validate_host_label(&label).unwrap_err());
        let shown = "é".repeat(40);
        assert!(msg.contains(&format!("\"{shown}\"...")), "{msg}");
        assert!(msg.contains("(100 characters in total)"), "{msg}");
    }

    #[test]
    fn verdict_serialises_snake_case() {
        let json = serde_json::to_string(&[
            Verdict::Pass,
            Verdict::Fail,
            Verdict::NoBudget,
            Verdict::Inconclusive,
        ]);
        assert_eq!(
            json.unwrap(),
            r#"["pass","fail","no_budget","inconclusive"]"#
        );
    }

    #[test]
    fn verdicts_with_error() {
        let le = budget(4.0, Comparison::Le);
        let v = |val: f64, err: f64| {
            Measurement::with_error("m", "ms", val, err, Some(le.clone()), None).verdict
        };
        assert_eq!(v(2.9, 1.0), Verdict::Pass);
        assert_eq!(v(3.0, 1.0), Verdict::Pass);
        assert_eq!(v(3.1, 1.0), Verdict::Inconclusive);
        assert_eq!(v(4.0, 1.0), Verdict::Inconclusive);
        assert_eq!(v(5.0, 1.0), Verdict::Inconclusive);
        assert_eq!(v(5.1, 1.0), Verdict::Fail);
        assert_eq!(v(4.0, 0.0), Verdict::Pass);
        assert_eq!(v(1.0, f64::NAN), Verdict::Inconclusive);
        assert_eq!(v(1.0, -1.0), Verdict::Inconclusive);
        assert_eq!(v(f64::NAN, 0.1), Verdict::Fail);
        let ge = budget(60.0, Comparison::Ge);
        assert_eq!(verdict_with_error(&ge, 61.0, 1.0), Verdict::Pass);
        assert_eq!(verdict_with_error(&ge, 60.5, 1.0), Verdict::Inconclusive);
        assert_eq!(verdict_with_error(&ge, 58.9, 1.0), Verdict::Fail);
        let none = Measurement::with_error("m", "ms", 9.0, 1.0, None, None);
        assert_eq!(none.verdict, Verdict::NoBudget);
        assert_eq!(none.error, Some(1.0));
    }

    #[test]
    fn version_1_reports_still_read() {
        let v1 = r#"{
          "schema_version": 1, "atlas_commit": "abc", "suite": "selftest",
          "host_label": "m1-mac", "started_utc": "2026-12-11T09:30:00Z",
          "host": {"os_name": "macOS", "os_version": "26", "kernel": "25",
                   "arch": "arm64", "cpu_brand": "Apple M1", "physical_cores": 8,
                   "logical_cores": 8, "memory_bytes": 8589934592},
          "gpu": null, "params": {},
          "measurements": [{"id": "x", "unit": "ms", "value": 1.0,
            "budget": {"limit": 4.0, "comparison": "le", "source": "SDD 19"},
            "stats": null, "verdict": "pass"}],
          "notes": []
        }"#;
        let r: Report = serde_json::from_str(v1).unwrap();
        assert_eq!(r.schema_version, 1);
        assert_eq!(r.measurements[0].error, None);
        assert_eq!(r.measurements[0].verdict, Verdict::Pass);
    }

    #[test]
    fn render_facts_round_trip_and_old_reports_read_without_them() {
        let mut r = Report::new("unit", "lbl", "abc");
        assert!(r.render.is_none());
        let plain = r.to_json().unwrap();
        assert!(!plain.contains("\"render\""), "absent stays absent");
        let back: Report = serde_json::from_str(&plain).unwrap();
        assert_eq!(back.render, None);
        r.render = Some(RenderInfo {
            aa: "msaa4".into(),
            samples: 4,
            hdr: true,
            caps: CapsInfo {
                hdr: true,
                msaa4: true,
                msaa4_ldr: false,
            },
            target_bytes: 123_456_789,
            bloom: Some("full".into()),
            reduced_from: None,
        });
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
        assert_eq!(back.render.as_ref().unwrap().label(), "hdr+msaa4");
        // A reduced run keeps what was asked for.
        r.render.as_mut().unwrap().reduced_from = Some("ldr".into());
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back.render.unwrap().reduced_from.as_deref(), Some("ldr"));
    }

    #[test]
    fn labels() {
        assert_eq!(quality_label("off", false), "ldr");
        assert_eq!(quality_label("off", true), "hdr");
        assert_eq!(quality_label("msaa4", false), "ldr+msaa4");
        assert_eq!(quality_label("msaa4", true), "hdr+msaa4");
    }

    #[test]
    fn error_is_omitted_when_absent_and_kept_when_present() {
        let plain = serde_json::to_string(&Measurement::new("m", "ms", 1.0, None, None)).unwrap();
        assert!(!plain.contains("error"), "{plain}");
        let back: Measurement = serde_json::from_str(&plain).unwrap();
        assert_eq!(back.error, None);
        let mut r = Report::new("unit", "lbl", "abc");
        r.measurements
            .push(Measurement::with_error("m", "ms", 1.0, 0.25, None, None));
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
        r.measurements[0].error = Some(f64::INFINITY);
        assert!(r.to_json().is_err());
    }

    #[test]
    fn non_finite_value_is_rejected_on_write() {
        let mut r = Report::new("unit", "lbl", "abc");
        r.measurements
            .push(Measurement::new("x", "ms", f64::NAN, None, None));
        assert!(r.to_json().is_err());
    }

    #[test]
    fn bad_suite_name_is_rejected_on_write() {
        let r = Report::new("../evil", "lbl", "abc");
        assert!(
            r.write(&std::env::temp_dir().join("atlas-bench-never"))
                .is_err()
        );
    }

    #[test]
    fn utc_formatting() {
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(format_utc(1_797_000_000), "2026-12-11T14:40:00Z");
    }

    #[test]
    fn round_trip() {
        let mut r = Report::new("unit", "test", "abc");
        r.gpu = Some(GpuInfo {
            name: "g".into(),
            vendor: 1,
            device: 2,
            device_type: "Discrete".into(),
            backend: "Vulkan".into(),
            driver: "d".into(),
            driver_info: "i".into(),
            present_mode: "Immediate".into(),
            surface_width: 2560,
            surface_height: 1440,
        });
        r.params = serde_json::json!({"scale": 10});
        let mut samples = [1.0, 2.0, 3.0];
        r.measurements.push(Measurement::new(
            "x",
            "ms",
            2.0,
            Some(budget(5.0, Comparison::Le)),
            Stats::from_samples(&mut samples),
        ));
        r.notes.push("note".into());
        let back: Report = serde_json::from_str(&r.to_json().unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn file_name_and_write() {
        let dir = std::env::temp_dir().join(format!("atlas-bench-test-{}", std::process::id()));
        let r = Report::new("unit", "lbl", "abc");
        let path = r.write(&dir).unwrap();
        assert_eq!(path.file_name().unwrap(), "lbl-unit.json");
        assert!(path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn host_facts_populated() {
        let h = HostInfo::collect();
        assert!(h.logical_cores >= 1);
        assert!(h.memory_bytes > 0);
        assert!(!h.os_name.is_empty());
        assert!(!h.arch.is_empty());
    }
}
