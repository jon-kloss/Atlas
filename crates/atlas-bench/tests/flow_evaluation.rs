//! Synthetic arithmetic and annotation checks for #642. No accuracy claim.

#[path = "flow_evaluation/schema.rs"]
mod schema;

use schema::{Kind, Marker, Sample, Vote};

const EXAMPLE: &str = include_str!("../../../docs/reports/m3/flow/example.toml");
const SOURCE: &str = include_str!("../../../docs/reports/m3/flow/example.py.txt");

fn example() -> Sample {
    toml::from_str(EXAMPLE).unwrap()
}

#[test]
fn worked_example_preserves_lines_and_disagreements() {
    let sample = example();
    let score = sample.counts().unwrap();
    assert_eq!(score.recall(), (1, 2));
    assert_eq!(score.precision, (1, 2));
    assert_eq!(score.extras.len(), 1);
    assert_eq!(score.extras.first().unwrap().identity, "demo._helper");
    assert_eq!(score.misses[0].identity, "demo.archive");
    let lines: Vec<_> = SOURCE.lines().collect();
    let missed = &score.misses[0].site;
    assert_eq!(lines[missed.line as usize - 1], "def archive(item):");
    let fp = score.false_positives[0];
    let line = fp.marker.site.line as usize;
    assert_eq!(lines[line - 1], "    return \"TODO\"");
    assert_eq!(fp.votes.first, Vote::Yes);
    assert_eq!(fp.votes.second, Vote::No);
    assert!(sample.final_score(&freeze(&sample)).is_err());
}

#[test]
fn malformed_or_unreviewed_input_is_invalid() {
    for (from, to) in [
        ("annotator =", "author ="),
        ("public_api", "unknown"),
        ("identity =", "id ="),
        ("second = \"yes\"", "second = \"pending\""),
        ("second = \"yes\"", "third = \"yes\""),
        ("column = 5", "unknown = 5"),
        ("rule =", "type ="),
    ] {
        let changed = EXAMPLE.replacen(from, to, 1);
        assert!(toml::from_str::<Sample>(&changed).is_err(), "{from}");
    }
    for (from, to) in [
        ("reviewer = \"B\"", "reviewer = \"a\""),
        ("demo.publish", " "),
        ("path = \"example.py.txt\"", "path = \"../example.py.txt\""),
        ("line = 1,", "line = 0,"),
        ("column = 5", "column = 0"),
        ("repo = \"fixture\"", "repo = \"unknown\""),
        ("decision = \"no\", ", ""),
        ("marked_debt", "unknown"),
        ("python", "unknown"),
        ("high", "medium"),
    ] {
        let changed = EXAMPLE.replacen(from, to, 1);
        let sample: Sample = toml::from_str(&changed).unwrap();
        assert!(sample.counts().is_err(), "{from}");
    }
}

#[test]
fn no_truth_or_no_emissions_cannot_meet_targets() {
    let mut sample = example();
    sample.detection.clear();
    assert_eq!(sample.counts().unwrap().recall(), (0, 2));
    sample.candidate.drain(..2);
    assert!(sample.counts().is_err());
    sample.candidate.clear();
    assert!(sample.counts().is_err());
    let mut sample = example();
    sample.flag.clear();
    assert!(sample.counts().is_err());
}

#[test]
fn duplicate_or_ambiguous_entries_are_invalid() {
    let mut sample = example();
    sample.detection.push(sample.detection[0].clone());
    assert!(sample.counts().is_err());
    sample.detection[2].site.line = 42;
    assert!(sample.counts().is_err());
    sample.detection.clear();
    sample.candidate[1].entry.site = sample.candidate[0].entry.site.clone();
    assert!(sample.counts().is_err());
}

#[test]
fn routes_must_be_canonical_before_counting() {
    let mut sample = example();
    for row in &mut sample.detection {
        row.kind = Kind::HttpRoute;
    }
    sample.detection[0].identity = "GET /users/*".into();
    sample.detection[1].identity = "POST /users/*".into();
    assert!(sample.counts().is_ok());
    for alias in [":id", "{id}", "<id>", "[id]", "*"] {
        sample.detection[1].identity = format!("GET /users/{alias}");
        assert!(sample.counts().is_err(), "{alias}");
    }
}

// Simulate an independent snapshot in memory for synthetic tests only.
fn freeze(sample: &Sample) -> Sample<Marker> {
    Sample {
        annotator: sample.annotator.clone(),
        reviewer: sample.reviewer.clone(),
        pins: sample.pins.clone(),
        candidate: sample.candidate.clone(),
        detection: sample.detection.clone(),
        flag: sample.flag.iter().map(|row| row.marker.clone()).collect(),
    }
}

// Exercise the manifest lookup with a real pin but invented rows only.
fn boundary() -> Sample {
    let pinned = EXAMPLE
        .replace("fixture", "django")
        .replace("synthetic", "839abf0081a919cce3b73c11830df1a3482f2443");
    let mut sample: Sample = toml::from_str(&pinned).unwrap();
    for i in 0..8 {
        let mut row = sample.candidate[0].clone();
        row.entry.kind = Kind::Test;
        row.entry.identity = format!("demo.test_{i}");
        row.entry.site.line = 20 + i;
        sample.detection.push(row.entry.clone());
        sample.candidate.push(row);
    }
    let false_positive = &sample.flag[0];
    let confirmed = &sample.flag[1];
    sample.flag = (0..500)
        .map(|i| {
            let template = if i < 25 { false_positive } else { confirmed };
            let mut flag = template.clone();
            flag.marker.site.line = i + 1;
            flag
        })
        .collect();
    sample
}

#[test]
fn exact_thresholds_and_extra_detections() {
    let mut sample = boundary();
    let frozen = freeze(&sample);
    let (score, meets_targets) = sample.final_score(&frozen).unwrap();
    assert_eq!(score.by_kind[&Kind::PublicApi], (1, 2));
    assert_eq!(score.by_kind[&Kind::Test], (8, 8));
    assert_eq!(score.recall(), (9, 10));
    assert_eq!(score.extras.len(), 1);
    assert_eq!(score.precision, (475, 500));
    assert!(meets_targets);

    sample.detection.reverse();
    sample.flag.reverse();
    assert!(sample.final_score(&frozen).unwrap().1);
    sample.flag[0].votes = sample.flag[499].votes.clone();
    let (score, meets_targets) = sample.final_score(&frozen).unwrap();
    assert_eq!(score.precision, (474, 500));
    assert!(!meets_targets);

    sample.flag[0].votes = sample.flag[1].votes.clone();
    sample.detection[0].site.line = 999;
    let (score, meets_targets) = sample.final_score(&freeze(&sample)).unwrap();
    assert_eq!(score.recall(), (8, 10));
    assert_eq!(score.precision, (475, 500));
    assert!(!meets_targets);
}

#[test]
fn missing_truth_and_substitutions_fail_even_above_threshold() {
    let mut sample = boundary();
    let frozen = freeze(&sample);
    let missed = sample.candidate.remove(1);
    assert_eq!(sample.counts().unwrap().recall(), (9, 9));
    assert!(sample.final_score(&frozen).is_err());
    sample.candidate.push(missed);
    sample.flag[0].marker.site.line = 999;
    assert!(sample.final_score(&frozen).is_err());
    sample.flag[0].marker.site.line = 1;
    assert!(sample.final_score(&frozen).unwrap().1);
    sample.detection.remove(1);
    assert!(sample.final_score(&frozen).is_err());
}

#[test]
fn final_sample_requires_distinct_reviewed_emissions_and_pins() {
    let mut sample = boundary();
    let frozen = freeze(&sample);
    let mut extra = sample.flag[0].clone();
    extra.marker.site.line = 501;
    sample.flag.push(extra);
    assert!(sample.final_score(&freeze(&sample)).is_err());
    sample.flag.truncate(499);
    assert!(sample.final_score(&freeze(&sample)).is_err());
    sample.flag.push(sample.flag[25].clone());
    sample.flag[499].marker.language = "rust".into();
    assert!(sample.final_score(&freeze(&sample)).is_err());
    sample.flag[499].marker.language = "python".into();
    sample.flag[499].marker.site.line = 500;
    sample.flag[0].votes.decision = None;
    assert!(sample.final_score(&frozen).is_err());
    sample.flag[0].votes = sample.flag[1].votes.clone();
    sample.flag[0].votes.reason = None;
    assert!(sample.final_score(&frozen).is_err());
    sample.flag[0].votes = sample.flag[1].votes.clone();
    assert!(sample.final_score(&frozen).unwrap().1);
    sample.pins.insert("django".into(), "0".repeat(40));
    assert!(sample.final_score(&freeze(&sample)).is_err());
}
