//! The findability kit check (#147) on the committed kit and on broken copies.

use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_bench::findability::{self, Kind, Mode, Target, TaskSet};

fn kit() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/reports/m1/findability")
}

/// A fresh copy of the committed kit with no results.
fn copy(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("atlas-find-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("sheets")).unwrap();
    std::fs::create_dir_all(d.join("results")).unwrap();
    let src = kit();
    std::fs::copy(src.join("tasks.toml"), d.join("tasks.toml")).unwrap();
    for p in findability::SLOTS {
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
    match findability::check(dir, None) {
        Ok(s) => panic!("expected problems, got {:?}", s.lines()),
        Err(e) => format!("{e:#}"),
    }
}

fn attempt(set: &str, target: &str, mode: &str, found: bool, seconds: u32) -> String {
    format!(
        "[[attempt]]\nset = \"{set}\"\ntarget = \"{target}\"\nmode = \"{mode}\"\nfound = {found}\nseconds = {seconds}\nwrong_selections = 0\nnote = \"\"\n\n"
    )
}

fn header(p: &str, familiar: &str) -> String {
    format!(
        "participant = \"{p}\"\nhost_label = \"m1-mac\"\natlas_commit = \"2e7d256\"\ndate = \"2026-12-20\"\nfamiliar_with = [{familiar}]\nknows_languages = [\"Rust\"]\n\n"
    )
}

/// The six attempts P1's sheet asks for: ripgrep in 3D, excalidraw in 2D.
fn p1_attempts() -> Vec<String> {
    let mut v = Vec::new();
    for t in ["file", "module", "symbol"] {
        v.push(attempt("ripgrep", &format!("ripgrep-{t}"), "3d", true, 60));
    }
    for t in ["file", "module", "symbol"] {
        v.push(attempt(
            "excalidraw",
            &format!("excalidraw-{t}"),
            "2d",
            t != "symbol",
            180,
        ));
    }
    v
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join("results").join(name), text).unwrap();
}

#[test]
fn committed_kit_passes() {
    let s = findability::check(&kit(), None).unwrap();
    assert_eq!(s.sets, 4);
    assert_eq!(s.targets, 12);
    assert!(s.recorded.is_empty());
    assert!(
        s.lines()
            .iter()
            .any(|l| l == "0 of 1 required participants recorded (decision 0042)")
    );
}

#[test]
fn unfilled_template_fails_and_filled_template_passes() {
    let d = copy("template");
    let t = std::fs::read_to_string(d.join("results/TEMPLATE.toml")).unwrap();
    write(&d, "P1.toml", &t);
    let e = problems(&d);
    assert!(e.contains("atlas_commit"), "{e}");
    assert!(e.contains("is not YYYY-MM-DD"), "{e}");
    assert!(e.contains("seconds 0 is outside"), "{e}");
    let filled = t
        .replace("atlas_commit = \"\"", "atlas_commit = \"2e7d256\"")
        .replace("date = \"\"", "date = \"2026-12-20\"")
        .replace("seconds = 0", "seconds = 42");
    write(&d, "P1.toml", &filled);
    let s = findability::check(&d, None).unwrap();
    assert_eq!(s.recorded.len(), 1);
}

#[test]
fn not_found_must_be_recorded_at_the_limit() {
    let d = copy("notfound");
    let mut a = p1_attempts();
    a[0] = attempt("ripgrep", "ripgrep-file", "3d", false, 90);
    write(&d, "P1.toml", &(header("P1", "") + &a.concat()));
    assert!(problems(&d).contains("not found is recorded with seconds = 180"));
}

#[test]
fn a_primary_set_never_run_in_one_mode_fails() {
    let d = copy("pairing");
    edit_tasks(
        &d,
        "participant = \"P2\"\norder = [{ set = \"ripgrep\", mode = \"2d\" }, { set = \"excalidraw\", mode = \"3d\" }]",
        "participant = \"P2\"\norder = [{ set = \"excalidraw\", mode = \"2d\" }, { set = \"ripgrep\", mode = \"3d\" }]",
    );
    edit_tasks(
        &d,
        "participant = \"P3\"\norder = [{ set = \"excalidraw\", mode = \"3d\" }, { set = \"ripgrep\", mode = \"2d\" }]",
        "participant = \"P3\"\norder = [{ set = \"ripgrep\", mode = \"3d\" }, { set = \"excalidraw\", mode = \"2d\" }]",
    );
    let e = problems(&d);
    assert!(
        e.contains("set excalidraw is run in 3d by 0 participant(s)"),
        "{e}"
    );
}

#[test]
fn full_results_are_summarised() {
    let d = copy("ok");
    write(&d, "P1.toml", &(header("P1", "") + &p1_attempts().concat()));
    let s = findability::check(&d, None).unwrap();
    assert_eq!(s.all_found(Mode::ThreeD), 1);
    assert_eq!(s.all_found(Mode::TwoD), 0);
    assert!(
        s.lines()
            .iter()
            .any(|l| l == "1 of 1 required participants recorded (decision 0042)")
    );
}

#[test]
fn substitute_is_accepted_for_a_familiar_repository() {
    let d = copy("sub");
    let mut a = p1_attempts();
    for (i, t) in ["file", "module", "symbol"].iter().enumerate() {
        a[i] = attempt("tokio", &format!("tokio-{t}"), "3d", true, 30);
    }
    write(&d, "P1.toml", &(header("P1", "\"ripgrep\"") + &a.concat()));
    findability::check(&d, None).unwrap();
}

#[test]
fn missing_attempt_fails() {
    let d = copy("missing");
    let mut a = p1_attempts();
    a.remove(4);
    write(&d, "P1.toml", &(header("P1", "") + &a.concat()));
    let e = problems(&d);
    assert!(e.contains("needs 6 attempts"), "{e}");
    assert!(
        e.contains("attempt missing for target excalidraw-module of set excalidraw in 2d"),
        "{e}"
    );
}

#[test]
fn repeated_target_fails() {
    let d = copy("repeat");
    let mut a = p1_attempts();
    a[1] = a[0].clone();
    write(&d, "P1.toml", &(header("P1", "") + &a.concat()));
    let e = problems(&d);
    assert!(e.contains("target ripgrep-file is repeated"), "{e}");
}

#[test]
fn mode_contradicting_the_sheet_fails() {
    let d = copy("mode");
    let mut a = p1_attempts();
    a[0] = attempt("ripgrep", "ripgrep-file", "2d", true, 60);
    write(&d, "P1.toml", &(header("P1", "") + &a.concat()));
    let e = problems(&d);
    assert!(e.contains("contradicts the sheet"), "{e}");
}

#[test]
fn substitute_without_familiarity_contradicts_the_sheet() {
    let d = copy("nosub");
    let mut a = p1_attempts();
    a[0] = attempt("tokio", "tokio-file", "3d", true, 60);
    write(&d, "P1.toml", &(header("P1", "") + &a.concat()));
    assert!(problems(&d).contains("contradicts the sheet"));
}

#[test]
fn participant_label_must_be_p1_to_p5() {
    let d = copy("label");
    write(
        &d,
        "P1.toml",
        &(header("Alex", "") + &p1_attempts().concat()),
    );
    let e = problems(&d);
    assert!(e.contains("is not one of P1 to P5"), "{e}");
    let d = copy("label6");
    write(&d, "P6.toml", &(header("P6", "") + &p1_attempts().concat()));
    assert!(problems(&d).contains("is not one of P1 to P5"));
}

#[test]
fn results_file_named_after_another_participant_fails() {
    let d = copy("name");
    write(&d, "P2.toml", &(header("P1", "") + &p1_attempts().concat()));
    assert!(problems(&d).contains("must be named P1.toml"));
}

#[test]
fn unknown_field_is_rejected() {
    let d = copy("field");
    let text = header("P1", "") + "name = \"someone\"\n" + &p1_attempts().concat();
    write(&d, "P1.toml", &text);
    assert!(problems(&d).contains("unknown field"));
}

#[test]
fn seconds_over_the_limit_fail() {
    let d = copy("secs");
    let mut a = p1_attempts();
    a[0] = attempt("ripgrep", "ripgrep-file", "3d", true, 181);
    write(&d, "P1.toml", &(header("P1", "") + &a.concat()));
    assert!(problems(&d).contains("outside 1 to the limit 180"));
}

fn edit_tasks(d: &Path, from: &str, to: &str) {
    let p = d.join("tasks.toml");
    let t = std::fs::read_to_string(&p).unwrap();
    assert!(t.contains(from), "{from}");
    std::fs::write(&p, t.replacen(from, to, 1)).unwrap();
}

#[test]
fn task_set_without_a_symbol_target_fails() {
    let d = copy("kinds");
    edit_tasks(&d, "kind = \"symbol\"", "kind = \"file\"");
    let e = problems(&d);
    assert!(
        e.contains("exactly one file, one module and one symbol"),
        "{e}"
    );
}

#[test]
fn commit_off_the_pin_fails() {
    let d = copy("pin");
    edit_tasks(
        &d,
        "669cb4c755db20b26c3af3d923c042ae224c7496",
        "0000000000000000000000000000000000000000",
    );
    assert!(problems(&d).contains("is not the pin"));
}

#[test]
fn symbol_prompt_giving_away_the_file_fails() {
    let d = copy("giveaway");
    edit_tasks(
        &d,
        "It is somewhere in the globset district.",
        "It is in glob.rs.",
    );
    assert!(problems(&d).contains("gives away the file"));
}

#[test]
fn sheet_out_of_step_with_tasks_fails() {
    let d = copy("sheet");
    edit_tasks(
        &d,
        "participant = \"P2\"\norder = [{ set = \"ripgrep\", mode = \"2d\" }, { set = \"excalidraw\", mode = \"3d\" }]",
        "participant = \"P2\"\norder = [{ set = \"ripgrep\", mode = \"3d\" }, { set = \"excalidraw\", mode = \"2d\" }]",
    );
    let e = problems(&d);
    assert!(e.contains("sheets/P2.md"), "{e}");
}

#[test]
fn one_mode_first_too_rarely_fails() {
    let d = copy("balance");
    for p in ["P2", "P4"] {
        let from = format!("participant = \"{p}\"\norder = [");
        let p_text = std::fs::read_to_string(d.join("tasks.toml")).unwrap();
        let start = p_text.find(&from).unwrap() + from.len();
        let end = start + p_text[start..].find('\n').unwrap();
        let line = &p_text[start..end];
        let swapped =
            "{ set = \"ripgrep\", mode = \"3d\" }, { set = \"excalidraw\", mode = \"2d\" }]";
        edit_tasks(&d, &format!("{from}{line}"), &format!("{from}{swapped}"));
    }
    let e = problems(&d);
    assert!(e.contains("2d goes first for 0 participant(s)"), "{e}");
}

// --- Against a repository -------------------------------------------------

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A small repository: `src/lib.rs` defines `Widget`, and `a/util.rs` and
/// `b/util.rs` share a base name.
fn fixture_repo(tag: &str) -> (PathBuf, String) {
    let d = std::env::temp_dir().join(format!("atlas-find-repo-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for (path, text) in [
        ("src/lib.rs", "pub struct Widget;\nfn widgets() {}\n"),
        ("a/util.rs", "fn a() {}\n"),
        ("b/util.rs", "fn b() {}\n"),
        ("src/net/mod.rs", "\n"),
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

fn target(id: &str, kind: Kind, path: &str, symbol: Option<&str>, prompt: &str) -> Target {
    Target {
        id: id.into(),
        kind,
        path: path.into(),
        symbol: symbol.map(Into::into),
        prompt: prompt.into(),
        skill: "s".into(),
    }
}

fn set(commit: &str, targets: Vec<Target>) -> TaskSet {
    TaskSet {
        id: "fx".into(),
        repo: "fx".into(),
        commit: commit.into(),
        primary: false,
        substitute: None,
        targets,
    }
}

#[test]
fn targets_present_in_the_repository_pass() {
    let (d, head) = fixture_repo("ok");
    let s = set(
        &head,
        vec![
            target(
                "f",
                Kind::File,
                "a/util.rs",
                None,
                "Find util.rs in folder a.",
            ),
            target("m", Kind::Module, "src/net", None, "Find net."),
            target(
                "s",
                Kind::Symbol,
                "src/lib.rs",
                Some("Widget"),
                "Find Widget.",
            ),
        ],
    );
    let p = findability::check_repo(&s, &d).unwrap();
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn missing_paths_ambiguous_names_and_absent_symbols_fail() {
    let (d, head) = fixture_repo("bad");
    let s = set(
        &head,
        vec![
            target("f", Kind::File, "src/main.rs", None, "Find main.rs."),
            target("dup", Kind::File, "a/util.rs", None, "Find util.rs."),
            target("m", Kind::Module, "src/web", None, "Find web."),
            target(
                "s",
                Kind::Symbol,
                "src/lib.rs",
                Some("widget"),
                "Find widget.",
            ),
        ],
    );
    let p = findability::check_repo(&s, &d).unwrap().join("\n");
    assert!(p.contains("no file src/main.rs"), "{p}");
    assert!(p.contains("2 files are named util.rs"), "{p}");
    assert!(p.contains("no folder src/web"), "{p}");
    assert!(p.contains("the name widget does not occur"), "{p}");
}

#[test]
fn commit_not_fetched_is_an_error() {
    let (d, _) = fixture_repo("nocommit");
    let s = set("1111111111111111111111111111111111111111", vec![]);
    let e = findability::check_repo(&s, &d).unwrap_err();
    assert!(format!("{e:#}").contains("atlas-testrepos fetch"), "{e:#}");
}

#[test]
fn cli_reports_zero_of_one() {
    let out = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["findability", "check", "--dir"])
        .arg(kit())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(
        s.contains("0 of 1 required participants recorded (decision 0042)"),
        "{s}"
    );
}

#[test]
fn cli_fails_with_a_clear_message() {
    let d = copy("cli");
    write(
        &d,
        "P1.toml",
        &(header("P1", "") + &p1_attempts()[..5].concat()),
    );
    let out = Command::new(env!("CARGO_BIN_EXE_atlas-bench"))
        .args(["findability", "check", "--dir"])
        .arg(&d)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let e = String::from_utf8(out.stderr).unwrap();
    assert!(e.contains("needs 6 attempts"), "{e}");
}

#[test]
fn sheet_prompt_out_of_step_with_tasks_fails() {
    let d = copy("prompt");
    edit_tasks(
        &d,
        "It is somewhere in the globset district.",
        "It is somewhere in the globset crate.",
    );
    let e = problems(&d);
    assert!(
        e.contains("sheets/P1.md: the prompt of target ripgrep-symbol differs"),
        "{e}"
    );
}
