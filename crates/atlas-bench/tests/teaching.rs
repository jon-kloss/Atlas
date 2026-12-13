//! The teaching kit check (#365) on the committed kit and on broken copies,
//! and its key check against a small fixture repository.

use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_bench::teaching::{self, Condition};

fn kit() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reports/teaching")
}

/// A fresh copy of the committed kit with no results.
fn copy(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("atlas-teach-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("sheets")).unwrap();
    std::fs::create_dir_all(d.join("results")).unwrap();
    let src = kit();
    std::fs::copy(src.join("tasks.toml"), d.join("tasks.toml")).unwrap();
    for p in ["P1", "P2", "P3", "P4", "P5"] {
        std::fs::copy(
            src.join("sheets").join(format!("{p}.md")),
            d.join("sheets").join(format!("{p}.md")),
        )
        .unwrap();
    }
    std::fs::copy(
        src.join("results/TEMPLATE.toml"),
        d.join("results/TEMPLATE.toml"),
    )
    .unwrap();
    d
}

fn problems(dir: &Path) -> String {
    match teaching::check(dir, None) {
        Ok(s) => panic!("expected problems, got {:?}", s.lines()),
        Err(e) => format!("{e:#}"),
    }
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join("results").join(name), text).unwrap();
}

fn edit(d: &Path, file: &str, from: &str, to: &str) {
    let p = d.join(file);
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.contains(from), "{file} has no {from:?}");
    std::fs::write(p, t.replacen(from, to, 1)).unwrap();
}

fn header(p: &str, familiar: &str, pair: &str) -> String {
    format!(
        "participant = \"{p}\"\nhost_label = \"m1-mac\"\natlas_commit = \"2e7d256\"\ndate = \"2027-03-02\"\nfamiliar_with = [{familiar}]\nknows_languages = [\"Rust\"]\npair = \"{pair}\"\n\n"
    )
}

/// A block for `set` in `cond` with the given answers.
#[allow(clippy::too_many_arguments)]
fn block(
    set: &str,
    cond: &str,
    explain: &str,
    front: &str,
    change: &str,
    predict: &str,
    recall: &str,
    links: &str,
) -> String {
    let tour = if cond == "atlas" { "taken" } else { "none" };
    let secs = |a: &str, limit: u32| if a.is_empty() { limit } else { 40 };
    format!(
        "[[block]]\nset = \"{set}\"\ncondition = \"{cond}\"\nai = \"off\"\ntour = \"{tour}\"\norientation_seconds = 240\nexplain_parts = [{explain}]\nfront_door_answer = \"{front}\"\nfront_door_seconds = {}\nwhere_to_change_answer = \"{change}\"\nwhere_to_change_seconds = {}\npredict_answer = \"{predict}\"\npredict_seconds = {}\nrecall_parts = [{recall}]\nrecall_links = [{links}]\nnote = \"\"\n\n",
        secs(front, 180),
        secs(change, 180),
        secs(predict, 120),
    )
}

/// P1 as on the sheet: ripgrep with Atlas, then tokio in the control.
fn p1() -> String {
    header("P1", "", "rust")
        + &block(
            "ripgrep",
            "atlas",
            "\"core\", \"ignore\", \"searcher\", \"printer\"",
            "crates/core/main.rs",
            "crates/core/flags/defs.rs",
            "no",
            "\"core\", \"ignore\", \"globset\"",
            "[\"core\", \"ignore\"], [\"globset\", \"ignore\"], [\"core\", \"globset\"]",
        )
        + &block(
            "tokio",
            "control",
            "\"runtime\", \"sync\"",
            "tokio/src/lib.rs",
            "",
            "no",
            "\"runtime\", \"time\"",
            "[\"time\", \"runtime\"]",
        )
}

#[test]
fn committed_kit_passes() {
    let s = teaching::check(&kit(), None).unwrap();
    assert_eq!(s.sets, 4);
    assert!(s.cited >= 40, "{}", s.cited);
    assert!(s.recorded.is_empty());
    let lines = s.lines();
    assert!(lines.iter().any(|l| l == "0 of 5 participants recorded"));
    assert!(lines.iter().any(|l| l.contains("no pass rule")));
}

#[test]
fn every_key_item_cites_a_source_and_quote() {
    let t: teaching::Tasks =
        toml::from_str(&std::fs::read_to_string(kit().join("tasks.toml")).unwrap()).unwrap();
    for s in &t.sets {
        for p in &s.parts {
            assert!(!p.cite.source.is_empty() && !p.cite.quote.is_empty());
        }
        for l in &s.links {
            assert!(!l.cite.source.is_empty() && !l.cite.quote.is_empty());
        }
        for a in s
            .front_door
            .answers
            .iter()
            .chain(&s.where_to_change.answers)
        {
            assert!(!a.cite.source.is_empty() && !a.cite.quote.is_empty());
        }
        assert!(!s.predict.evidence.is_empty());
    }
}

#[test]
fn unfilled_template_fails_and_filled_template_passes() {
    let d = copy("template");
    let t = std::fs::read_to_string(d.join("results/TEMPLATE.toml")).unwrap();
    write(&d, "P1.toml", &t);
    let e = problems(&d);
    assert!(e.contains("atlas_commit"), "{e}");
    assert!(e.contains("is not YYYY-MM-DD"), "{e}");
    assert!(e.contains("front-door seconds 0 is outside"), "{e}");
    assert!(e.contains("orientation_seconds 0 is outside"), "{e}");
    assert!(e.contains("ai \"\" is not"), "{e}");
    let filled = t
        .replace("atlas_commit = \"\"", "atlas_commit = \"2e7d256\"")
        .replace("date = \"\"", "date = \"2027-03-02\"")
        .replace("front_door_seconds = 0", "front_door_seconds = 180")
        .replace(
            "where_to_change_seconds = 0",
            "where_to_change_seconds = 180",
        )
        .replace("predict_seconds = 0", "predict_seconds = 120")
        .replace("orientation_seconds = 0", "orientation_seconds = 300")
        .replacen(
            "ai = \"\"\ntour = \"\"",
            "ai = \"off\"\ntour = \"not available\"",
            1,
        )
        .replacen("ai = \"\"\ntour = \"\"", "ai = \"on\"\ntour = \"none\"", 1);
    write(&d, "P1.toml", &filled);
    let s = teaching::check(&d, None).unwrap();
    assert_eq!(s.recorded.len(), 1);
}

#[test]
fn results_are_scored_against_the_key() {
    let d = copy("score");
    write(&d, "P1.toml", &p1());
    let s = teaching::check(&d, None).unwrap();
    let atlas = &s.recorded["P1"][&Condition::Atlas];
    assert_eq!(atlas.set, "ripgrep");
    assert_eq!((atlas.explain_parts, atlas.key_parts), (4, 6));
    assert!(atlas.front_door);
    // A file inside the key folder counts as the folder.
    assert!(atlas.where_to_change);
    assert!(atlas.predict);
    assert_eq!(atlas.recall_parts, 3);
    // core - globset is not a link in the key.
    assert_eq!((atlas.recall_links, atlas.key_links), (2, 5));
    let control = &s.recorded["P1"][&Condition::Control];
    assert_eq!(control.set, "tokio");
    assert!(!control.front_door);
    assert!(!control.where_to_change);
    assert!(!control.predict, "tokio's key says yes");
    assert_eq!(control.recall_links, 1);
    let lines = s.lines().join("\n");
    assert!(lines.contains("1 of 5 participants recorded"), "{lines}");
    assert!(
        lines.contains("atlas: explain 4 of 6 key parts; front door 1/1"),
        "{lines}"
    );
}

#[test]
fn a_part_outside_the_key_fails() {
    let d = copy("part");
    write(
        &d,
        "P1.toml",
        &p1().replacen(
            "\"core\", \"ignore\", \"searcher\"",
            "\"core\", \"walker\"",
            1,
        ),
    );
    let e = problems(&d);
    assert!(
        e.contains("\"walker\", which is not a part in the key"),
        "{e}"
    );
}

#[test]
fn a_line_to_a_box_not_drawn_fails() {
    let d = copy("line");
    write(
        &d,
        "P1.toml",
        &p1().replacen("[\"time\", \"runtime\"]", "[\"time\", \"net\"]", 1),
    );
    let e = problems(&d);
    assert!(e.contains("net is not in recall_parts"), "{e}");
}

#[test]
fn no_answer_must_be_recorded_at_the_limit() {
    let d = copy("limit");
    write(
        &d,
        "P1.toml",
        &p1().replacen(
            "where_to_change_seconds = 180",
            "where_to_change_seconds = 90",
            1,
        ),
    );
    let e = problems(&d);
    assert!(e.contains("where-to-change has no answer"), "{e}");
}

#[test]
fn condition_or_set_contradicting_the_sheet_fails() {
    let d = copy("cond");
    write(
        &d,
        "P1.toml",
        &p1().replacen("condition = \"atlas\"", "condition = \"control\"", 1),
    );
    let e = problems(&d);
    assert!(e.contains("the sheet runs set ripgrep with Atlas"), "{e}");
}

#[test]
fn tour_must_fit_the_condition() {
    let d = copy("tour");
    write(
        &d,
        "P1.toml",
        &p1().replacen("tour = \"none\"", "tour = \"taken\"", 1),
    );
    let e = problems(&d);
    assert!(
        e.contains("tour \"taken\" must be one of [\"none\"]"),
        "{e}"
    );
}

#[test]
fn substitute_pair_is_used_for_a_familiar_repository() {
    let d = copy("sub");
    // P1's pair is ripgrep and tokio; a participant who knows tokio runs
    // excalidraw with Atlas and django in the control instead.
    let text = header("P1", "\"tokio\"", "apps")
        + &block(
            "excalidraw",
            "atlas",
            "\"app\"",
            "excalidraw-app/index.tsx",
            "packages/excalidraw/locales",
            "yes",
            "\"app\", \"editor\"",
            "[\"app\", \"editor\"]",
        )
        + &block(
            "django",
            "control",
            "\"models\"",
            "django/__main__.py",
            "django/db",
            "yes",
            "\"models\"",
            "",
        );
    write(&d, "P1.toml", &text);
    let s = teaching::check(&d, None).unwrap();
    let a = &s.recorded["P1"][&Condition::Atlas];
    assert!(a.front_door && a.where_to_change && a.predict);
    let c = &s.recorded["P1"][&Condition::Control];
    assert!(c.front_door && c.predict);
    assert!(!c.where_to_change, "django/db is above the key folder");
    // The sheet's own pair is now a contradiction.
    write(
        &d,
        "P1.toml",
        &p1().replacen("familiar_with = []", "familiar_with = [\"ripgrep\"]", 1),
    );
    let e = problems(&d);
    assert!(
        e.contains("the sheet runs set excalidraw with Atlas"),
        "{e}"
    );
}

#[test]
fn pair_must_be_the_pair_run() {
    let d = copy("pair");
    write(
        &d,
        "P1.toml",
        &p1().replacen("pair = \"rust\"", "pair = \"apps\"", 1),
    );
    let e = problems(&d);
    assert!(
        e.contains("pair \"apps\" is not the pair run, \"rust\""),
        "{e}"
    );
}

#[test]
fn neighbours_are_recorded_with_atlas_only() {
    let d = copy("neigh");
    let with = p1().replacen(
        "note = \"\"",
        "recall_neighbours = [[\"core\", \"ignore\"], [\"ignore\", \"globset\"]]\nnote = \"\"",
        1,
    );
    write(&d, "P1.toml", &with);
    let s = teaching::check(&d, None).unwrap();
    assert_eq!(s.recorded["P1"][&Condition::Atlas].recall_neighbours, 2);
    let lines = s.lines().join("\n");
    assert!(lines.contains("pairs run: rust 1"), "{lines}");
    assert!(
        lines.contains("atlas: 2 neighbouring boxes recorded (information, not scored)"),
        "{lines}"
    );
    // In the control block (the second note) it is refused.
    let i = p1().rfind("note = \"\"").unwrap();
    let mut control = p1();
    control.replace_range(
        i..i + 9,
        "recall_neighbours = [[\"time\", \"runtime\"]]\nnote = \"\"",
    );
    write(&d, "P1.toml", &control);
    let e = problems(&d);
    assert!(e.contains("recorded with Atlas only"), "{e}");
}

#[test]
fn tour_not_available_is_accepted_with_atlas() {
    let d = copy("notour");
    write(
        &d,
        "P1.toml",
        &p1().replacen("tour = \"taken\"", "tour = \"not available\"", 1),
    );
    teaching::check(&d, None).unwrap();
}

#[test]
fn a_long_quote_fails() {
    let d = copy("quote");
    let long = "x".repeat(200);
    edit(
        &d,
        "tasks.toml",
        "quote = \"Defines all of the flags available in ripgrep.\"",
        &format!("quote = \"{long}\""),
    );
    let e = problems(&d);
    assert!(e.contains("one line of at most 160 characters"), "{e}");
}

#[test]
fn familiar_with_both_pairs_cannot_run_the_slot() {
    let d = copy("both");
    write(
        &d,
        "P1.toml",
        &p1().replacen(
            "familiar_with = []",
            "familiar_with = [\"ripgrep\", \"django\"]",
            1,
        ),
    );
    let e = problems(&d);
    assert!(e.contains("this slot cannot be run with them"), "{e}");
}

#[test]
fn participant_label_must_be_p1_to_p5() {
    let d = copy("label");
    write(
        &d,
        "P1.toml",
        &p1().replacen("participant = \"P1\"", "participant = \"Jane\"", 1),
    );
    let e = problems(&d);
    assert!(e.contains("participant numbers only"), "{e}");
}

#[test]
fn unknown_field_is_rejected() {
    let d = copy("field");
    write(
        &d,
        "P1.toml",
        &p1().replacen("note = \"\"", "name = \"x\"", 1),
    );
    let e = problems(&d);
    assert!(e.contains("cannot be read"), "{e}");
}

#[test]
fn commit_off_the_pin_fails() {
    let d = copy("pin");
    edit(
        &d,
        "tasks.toml",
        "669cb4c755db20b26c3af3d923c042ae224c7496",
        "0000000000000000000000000000000000000001",
    );
    let e = problems(&d);
    assert!(e.contains("is not the pin"), "{e}");
}

#[test]
fn prompt_giving_away_the_answer_fails() {
    let d = copy("giveaway");
    edit(
        &d,
        "tasks.toml",
        "Where does the rg program start when you run it? Show me the file.",
        "Where does the rg program start? It is main.rs.",
    );
    let e = problems(&d);
    assert!(e.contains("the prompt gives away \"main.rs\""), "{e}");
}

#[test]
fn prompt_naming_the_file_stem_fails() {
    let d = copy("stem");
    edit(
        &d,
        "tasks.toml",
        "Where does the rg program start when you run it? Show me the file.",
        "Where is the main of rg? Show me the file.",
    );
    let e = problems(&d);
    assert!(e.contains("the prompt gives away \"main\""), "{e}");
}

#[test]
fn predict_no_needs_an_absent_quote() {
    let d = copy("predict");
    edit(&d, "tasks.toml", "absent = true\n", "");
    let e = problems(&d);
    assert!(
        e.contains("a no for predict needs one quote that is absent"),
        "{e}"
    );
}

#[test]
fn a_link_to_an_unknown_part_fails() {
    let d = copy("link");
    edit(
        &d,
        "tasks.toml",
        "a = \"ignore\"\nb = \"globset\"",
        "a = \"ignore\"\nb = \"walk\"",
    );
    let e = problems(&d);
    assert!(e.contains("walk is not a part of this set"), "{e}");
}

#[test]
fn sheet_out_of_step_with_tasks_fails() {
    let d = copy("sheet");
    edit(
        &d,
        "sheets/P1.md",
        "Order: ripgrep with Atlas, then tokio with the editor and README",
        "Order: tokio with Atlas, then ripgrep with the editor and README",
    );
    edit(&d, "sheets/P1.md", "Show me the file.", "Show me.");
    let e = problems(&d);
    assert!(e.contains("sheets/P1.md: needs exactly one line"), "{e}");
    assert!(e.contains("the front-door prompt of set"), "{e}");
}

#[test]
fn one_condition_first_too_rarely_fails() {
    let d = copy("first");
    for (from, to) in [
        (
            "order = [{ set = \"excalidraw\", condition = \"control\" }, { set = \"django\", condition = \"atlas\" }]",
            "order = [{ set = \"django\", condition = \"atlas\" }, { set = \"excalidraw\", condition = \"control\" }]",
        ),
        (
            "order = [{ set = \"django\", condition = \"control\" }, { set = \"excalidraw\", condition = \"atlas\" }]",
            "order = [{ set = \"excalidraw\", condition = \"atlas\" }, { set = \"django\", condition = \"control\" }]",
        ),
    ] {
        edit(&d, "tasks.toml", from, to);
    }
    let e = problems(&d);
    assert!(e.contains("control goes first for 0 participant(s)"), "{e}");
}

#[test]
fn cli_checks_the_committed_kit() {
    let out = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["teaching", "check", "--dir"])
        .arg(kit())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(stdout.contains("teaching kit OK"), "{stdout}");
    let bad = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["teaching", "judge"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

// --- Against a repository -------------------------------------------------

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn fixture_repo(tag: &str) -> (PathBuf, String) {
    let d = std::env::temp_dir().join(format!("atlas-teach-repo-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (path, text) in [
        (
            "README.md",
            "The engine does the work.\nThe cli reads flags.\n",
        ),
        ("engine/lib.rs", "pub fn run() {}\n"),
        ("engine/inner/deep.rs", "use std::io;\n"),
        ("cli/main.rs", "use engine::run;\nfn main() { run() }\n"),
    ] {
        let p = d.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    git(&d, &["init", "-q"]);
    git(&d, &["add", "."]);
    git(&d, &["commit", "-q", "-m", "fixture"]);
    let head = git(&d, &["rev-parse", "HEAD"]);
    (d, head)
}

fn fixture_set(commit: &str, edits: &[(&str, &str)]) -> teaching::TaskSet {
    let mut text = format!(
        r#"
id = "fx"
repo = "fx"
commit = "{commit}"
[[part]]
id = "engine"
name = "engine"
does = "does the work"
accept = ["engine"]
paths = ["engine"]
source = "README.md"
quote = "The engine does the work."
[[part]]
id = "cli"
name = "cli"
does = "reads flags"
accept = ["cli"]
paths = ["cli/main.rs"]
source = "README.md"
quote = "The cli reads flags."
[[link]]
a = "cli"
b = "engine"
source = "cli/main.rs"
quote = "use engine::run;"
[explain]
prompt = "e"
[front-door]
prompt = "f"
[[front-door.answer]]
path = "cli/main.rs"
symbol = "main"
source = "cli/main.rs"
quote = "fn main()"
[where-to-change]
prompt = "w"
[[where-to-change.answer]]
path = "engine"
source = "engine/lib.rs"
quote = "pub fn run"
[predict]
prompt = "p"
answer = "no"
[[predict.evidence]]
source = "engine"
quote = "use cli"
absent = true
[recall]
prompt = "r"
"#
    );
    for (from, to) in edits {
        assert!(text.contains(from), "{from}");
        text = text.replacen(from, to, 1);
    }
    toml::from_str(&text).unwrap()
}

#[test]
fn keys_present_in_the_repository_pass() {
    let (d, head) = fixture_repo("ok");
    let p = teaching::check_repo(&fixture_set(&head, &[]), &d).unwrap();
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn keys_missing_from_the_repository_fail() {
    let (d, head) = fixture_repo("bad");
    let s = fixture_set(
        &head,
        &[
            (
                "quote = \"The cli reads flags.\"",
                "quote = \"The cli reads options.\"",
            ),
            ("paths = [\"engine\"]", "paths = [\"engine2\"]"),
            ("symbol = \"main\"", "symbol = \"start\""),
            (
                "path = \"engine\"\nsource",
                "path = \"engine/lib.rs\"\nsource",
            ),
            ("quote = \"use cli\"", "quote = \"use std::io;\""),
            (
                "source = \"cli/main.rs\"\nquote = \"use engine::run;\"",
                "source = \"cli/lib.rs\"\nquote = \"use engine::run;\"",
            ),
        ],
    );
    let p = teaching::check_repo(&s, &d).unwrap().join("\n");
    assert!(p.contains("does not occur in README.md"), "{p}");
    assert!(p.contains("no file or folder engine2"), "{p}");
    assert!(p.contains("the name start does not occur"), "{p}");
    assert!(p.contains("no folder engine/lib.rs"), "{p}");
    assert!(
        p.contains("occurs in engine/inner/deep.rs, under engine"),
        "{p}"
    );
    assert!(p.contains("no file cli/lib.rs"), "{p}");
}

#[test]
fn missing_repository_is_an_error() {
    let (_, head) = fixture_repo("none");
    let d = std::env::temp_dir().join(format!("atlas-teach-norepo-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let e = teaching::check_repo(&fixture_set(&head, &[]), &d).unwrap_err();
    assert!(
        format!("{e:#}").contains("fetch it with atlas-testrepos"),
        "{e:#}"
    );
}

#[test]
fn a_three_part_link_fails() {
    let d = copy("three");
    write(
        &d,
        "P1.toml",
        &p1().replacen(
            "[\"core\", \"ignore\"], [\"globset\"",
            "[\"core\", \"ignore\", \"globset\"], [\"globset\"",
            1,
        ),
    );
    let e = problems(&d);
    assert!(
        e.contains("recall_links has an entry with 3 part ids"),
        "{e}"
    );
}

#[test]
fn an_email_in_a_note_fails_without_echo() {
    let d = copy("email");
    write(
        &d,
        "P1.toml",
        &p1().replacen("note = \"\"", "note = \"mail pat.example@example.org\"", 1),
    );
    let e = problems(&d);
    assert!(
        e.contains("note holds something shaped like an e-mail"),
        "{e}"
    );
    assert!(
        !e.contains("pat.example") && !e.contains("example.org"),
        "{e}"
    );
}

#[test]
fn email_shapes() {
    assert!(teaching::looks_like_email("a.b@c.io"));
    assert!(teaching::looks_like_email("mail x@y.io."));
    assert!(teaching::looks_like_email("x@y.io, thanks"));
    assert!(!teaching::looks_like_email("@excalidraw/math and a @ b"));
    assert!(!teaching::looks_like_email("see x@localhost"));
}

#[test]
fn recall_comes_before_predict() {
    use teaching::TaskKind::*;
    let at = |k| {
        teaching::TaskKind::ALL
            .iter()
            .position(|x| *x == k)
            .unwrap()
    };
    assert!(at(Recall) < at(Predict));
}

#[test]
fn a_prompt_naming_a_later_scored_part_fails() {
    let d = copy("later");
    edit(
        &d,
        "tasks.toml",
        "Where does the rg program start when you run it? Show me the file.",
        "Where does the rg program start when you run it, past globset? Show me the file.",
    );
    let e = problems(&d);
    assert!(
        e.contains("the front-door prompt names part globset, which recall scores later"),
        "{e}"
    );
}

#[test]
fn sheet_with_tasks_out_of_order_fails() {
    let d = copy("order");
    let p = d.join("sheets/P1.md");
    let text = std::fs::read_to_string(&p).unwrap();
    let mut rows: Vec<&str> = text.lines().collect();
    let r = rows
        .iter()
        .position(|l| l.starts_with("| 4 | Recall"))
        .unwrap();
    rows.swap(r, r + 1);
    std::fs::write(&p, rows.join("\n")).unwrap();
    let e = problems(&d);
    assert!(
        e.contains("sheets/P1.md: the predict prompt of set ripgrep is out of order")
            || e.contains("out of order"),
        "{e}"
    );
}
