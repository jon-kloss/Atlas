//! Replays one history under several container-growth rules and survey
//! slacks and prints one Markdown table row per combination (spike #178).
//!
//! `cargo run --release -p atlas-layout --example replay_rules -- (--history FILE | --synthetic [--files N] [--commits N] [--seed S]) [--rules sdd,push,parent,annex,hybrid:1] [--slack 112,125,150] [--rule3 sdd,nudge,hold] [--window N] [--twice]`
//!
//! `--history` reads a history written by
//! `docs/research/layout-stability/git_history.py`; `--synthetic` uses the
//! seeded generator of story #94 (defaults 20,000 files, 500 commits, seed
//! 1). `--slack` gives survey slack in hundredths (112 is the SDD's 1.12).
//! `--rule3` lists rule 3 variants (`atlas_layout::Rule3`).
//! Each row splits the moved files by cause: a move to another directory in
//! the history, a container moved by the growth rule, a bucket change that
//! left its old plot, and a nudge (a bucket change whose new plot covers part
//! of the old one). `--twice` replays each combination twice and stops if the two reports
//! differ. Timings go to stderr.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use atlas_core::NodeId;
use atlas_layout::{
    Bucket, Change, ContainerIn, ContainerKind, FileIn, Growth, HistoryParams, LiveLayout, Measure,
    Rect, Replay, ReplayReport, Role, Rule3, SurveyRules, survey_with, synthetic_history,
};

fn usage(why: &str) -> ! {
    eprintln!(
        "{why}\nusage: replay_rules (--history FILE | --synthetic [--files N] [--commits N] [--seed S]) [--rules LIST] [--slack LIST] [--rule3 sdd,nudge,hold] [--window N] [--twice]"
    );
    std::process::exit(2)
}

/// Flags that take a value, and flags that stand alone.
const VALUED: [&str; 8] = [
    "--history",
    "--files",
    "--commits",
    "--seed",
    "--rules",
    "--slack",
    "--rule3",
    "--window",
];
const SWITCHES: [&str; 2] = ["--synthetic", "--twice"];

/// Checks that every argument is a known flag, that each valued flag has a
/// value and appears once, and that exactly one of `--history` and
/// `--synthetic` is given.
fn check_args(args: &[String]) -> Result<(), String> {
    let mut seen: Vec<&str> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let a = a.as_str();
        if seen.contains(&a) {
            return Err(format!("{a} given twice"));
        }
        seen.push(a);
        if VALUED.contains(&a) {
            match it.next() {
                Some(v) if !v.starts_with("--") => {}
                _ => return Err(format!("{a} needs a value")),
            }
        } else if !SWITCHES.contains(&a) {
            return Err(if a.starts_with("--") {
                format!("unknown flag {a}")
            } else {
                format!("unexpected argument {a}")
            });
        }
    }
    match (seen.contains(&"--history"), seen.contains(&"--synthetic")) {
        (true, true) => Err(String::from("give --history or --synthetic, not both")),
        (false, false) => Err(String::from("give --history FILE or --synthetic")),
        _ => Ok(()),
    }
}

fn value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == name)?;
    Some(
        args.get(i + 1)
            .unwrap_or_else(|| usage(&format!("{name} needs a value"))),
    )
}

fn number(args: &[String], name: &str, default: u64) -> u64 {
    value(args, name).map_or(default, |v| {
        v.parse()
            .unwrap_or_else(|_| usage(&format!("{name} needs a whole number")))
    })
}

/// A start tree and one batch per commit.
struct History {
    name: String,
    tree: ContainerIn,
    commits: Vec<Vec<Change>>,
}

fn container(id: u64, kind: ContainerKind, first_commit: i64, path: &str) -> ContainerIn {
    ContainerIn {
        id: NodeId(id),
        kind,
        role: Role::Library,
        pinned_order: None,
        first_commit,
        path: path.as_bytes().to_vec(),
        children: Vec::new(),
        files: Vec::new(),
    }
}

fn measure(kind: &str, n: &str) -> Measure {
    let n: u64 = n.parse().expect("a measure");
    match kind {
        "L" => Measure::Lines(u32::try_from(n).unwrap_or(u32::MAX)),
        _ => Measure::AssetBytes(n),
    }
}

/// Reads the text format of `git_history.py`.
fn read_history(path: &str) -> History {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| usage(&format!("{path}: {e}")));
    let mut name = String::new();
    let mut city = container(1, ContainerKind::City, 0, "");
    let mut districts: BTreeMap<u64, ContainerIn> = BTreeMap::new();
    let mut modules: BTreeMap<u64, (u64, ContainerIn)> = BTreeMap::new();
    // Every live file: measure, first commit, path.
    let mut files: BTreeMap<u64, (Measure, i64, String)> = BTreeMap::new();
    let mut lines = text.lines().peekable();
    // The start tree.
    while let Some(l) = lines.next_if(|l| !l.starts_with("C\t")) {
        let f: Vec<&str> = l.split('\t').collect();
        match f[0] {
            "H" => name = format!("{} (last {} first-parent commits)", f[1], f[4]),
            "D" => {
                let id = f[1].parse().unwrap();
                districts.insert(
                    id,
                    container(id, ContainerKind::District, f[2].parse().unwrap(), f[3]),
                );
            }
            "M" => {
                let id = f[1].parse().unwrap();
                let c = container(id, ContainerKind::Module, f[3].parse().unwrap(), f[4]);
                modules.insert(id, (f[2].parse().unwrap(), c));
            }
            "F" => {
                let id: u64 = f[1].parse().unwrap();
                let m = measure(f[4], f[5]);
                let fc: i64 = f[3].parse().unwrap();
                files.insert(id, (m, fc, f[6].to_string()));
                let module: u64 = f[2].parse().unwrap();
                modules
                    .get_mut(&module)
                    .expect("module listed")
                    .1
                    .files
                    .push(FileIn {
                        id: NodeId(id),
                        measure: m,
                        first_commit: fc,
                        path: f[6].as_bytes().to_vec(),
                    });
            }
            other => panic!("unexpected record {other} in the start tree"),
        }
    }
    for (_, (d, m)) in std::mem::take(&mut modules) {
        districts
            .get_mut(&d)
            .expect("district listed")
            .children
            .push(m);
    }
    city.children = districts.into_values().collect();

    let mut commits = Vec::new();
    let mut body: Vec<Vec<&str>> = Vec::new();
    let mut flush = |body: &mut Vec<Vec<&str>>,
                     files: &mut BTreeMap<u64, (Measure, i64, String)>| {
        commits.push(batch(body, files));
        body.clear();
    };
    let mut started = false;
    for l in lines {
        let f: Vec<&str> = l.split('\t').collect();
        if f[0] == "C" {
            if started {
                flush(&mut body, &mut files);
            }
            started = true;
        } else {
            body.push(f);
        }
    }
    if started {
        flush(&mut body, &mut files);
    }
    History {
        name,
        tree: city,
        commits,
    }
}

/// The batch of one commit's records.
fn batch(records: &[Vec<&str>], files: &mut BTreeMap<u64, (Measure, i64, String)>) -> Vec<Change> {
    let mut new_d: BTreeMap<u64, ContainerIn> = BTreeMap::new();
    let mut new_m: BTreeMap<u64, (u64, ContainerIn)> = BTreeMap::new();
    let mut out = Vec::new();
    // Measures first, so a file moved into a new module carries its new one.
    let mut measured: BTreeMap<u64, Measure> = BTreeMap::new();
    for f in records.iter().filter(|f| f[0] == "S") {
        measured.insert(f[1].parse().unwrap(), measure(f[2], f[3]));
    }
    let mut folded: BTreeSet<u64> = BTreeSet::new();
    for f in records {
        match f[0] {
            "+D" => {
                let id = f[1].parse().unwrap();
                new_d.insert(
                    id,
                    container(id, ContainerKind::District, f[2].parse().unwrap(), f[3]),
                );
            }
            "+M" => {
                let id = f[1].parse().unwrap();
                let c = container(id, ContainerKind::Module, f[3].parse().unwrap(), f[4]);
                new_m.insert(id, (f[2].parse().unwrap(), c));
            }
            "R" => {
                let id: u64 = f[1].parse().unwrap();
                files.remove(&id);
                out.push(Change::Remove(NodeId(id)));
            }
            "V" => {
                let id: u64 = f[1].parse().unwrap();
                let module: u64 = f[2].parse().unwrap();
                let e = files.get_mut(&id).expect("live file");
                e.2 = f[3].to_string();
                if let Some(m) = new_m.get_mut(&module) {
                    if let Some(&nm) = measured.get(&id) {
                        e.0 = nm;
                        folded.insert(id);
                    }
                    m.1.files.push(FileIn {
                        id: NodeId(id),
                        measure: e.0,
                        first_commit: e.1,
                        path: f[3].as_bytes().to_vec(),
                    });
                } else {
                    out.push(Change::Rename {
                        id: NodeId(id),
                        new_path: f[3].as_bytes().to_vec(),
                        new_parent: NodeId(module),
                    });
                }
            }
            "S" => {
                let id: u64 = f[1].parse().unwrap();
                if !folded.contains(&id) {
                    let m = measured[&id];
                    files.get_mut(&id).expect("live file").0 = m;
                    out.push(Change::Measure(NodeId(id), m));
                }
            }
            "+F" => {
                let id: u64 = f[1].parse().unwrap();
                let module: u64 = f[2].parse().unwrap();
                let m = measure(f[4], f[5]);
                let fc: i64 = f[3].parse().unwrap();
                files.insert(id, (m, fc, f[6].to_string()));
                let fi = FileIn {
                    id: NodeId(id),
                    measure: m,
                    first_commit: fc,
                    path: f[6].as_bytes().to_vec(),
                };
                match new_m.get_mut(&module) {
                    Some(nm) => nm.1.files.push(fi),
                    None => out.push(Change::Add(fi, NodeId(module))),
                }
            }
            other => panic!("unexpected record {other} in a commit"),
        }
    }
    for (_, (d, m)) in new_m {
        match new_d.get_mut(&d) {
            Some(nd) => nd.children.push(m),
            None => out.push(Change::AddContainer(m, NodeId(d))),
        }
    }
    for (_, d) in new_d {
        out.push(Change::AddContainer(d, NodeId(1)));
    }
    out
}

/// One combination of rules.
#[derive(Clone, Copy)]
struct Rules {
    growth: Growth,
    slack: u64,
    rule3: Rule3,
}

/// Why a file moved within a window, most telling first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    /// The history moved it to another directory.
    Directory,
    /// Its container moved (rule 4 or a candidate).
    Carried,
    /// It changed bucket and moved clear of its old plot (rule 3).
    Bucket,
    /// It changed bucket and its new plot covers part of its old one.
    Nudge,
}

/// The window counts of one replay, split by cause.
#[derive(Clone, PartialEq, Eq)]
struct Split {
    /// Worst window share (moved, plots at start) for: every move (the
    /// gate number), moves not caused by a directory move in the history,
    /// and those without nudges either.
    worst: [(u64, u64); 3],
    over: [usize; 3],
}

fn worse(a: (u64, u64), b: (u64, u64)) -> bool {
    u128::from(a.0) * u128::from(b.1.max(1)) > u128::from(b.0) * u128::from(a.1.max(1))
}

const NONE_POS: u64 = u64::MAX;

/// Annexes made and live, files with a held footprint at the end.
type Extra = ((u64, usize), usize);

fn run(h: &History, window: usize, x: Rules) -> (ReplayReport, Split, Extra, f64) {
    let rules = SurveyRules {
        slack_num: x.slack,
        slack_den: 100,
    };
    let t = Instant::now();
    let mut live =
        LiveLayout::from_layout(survey_with(&h.tree, &rules), &h.tree).expect("the survey builds");
    live.set_growth(x.growth);
    live.set_new_container_rules(rules);
    live.set_rule3(x.rule3);
    let mut r = Replay::from_live(live, window);
    // The tree module of every file, from the changes.
    let mut module: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    let mut stack = vec![&h.tree];
    let mut measures: BTreeMap<NodeId, Measure> = BTreeMap::new();
    while let Some(c) = stack.pop() {
        module.extend(c.files.iter().map(|f| (f.id, c.id)));
        measures.extend(c.files.iter().map(|f| (f.id, f.measure)));
        stack.extend(&c.children);
    }
    // Dense file index, positions per commit, causes per commit.
    let mut index: BTreeMap<NodeId, usize> = BTreeMap::new();
    let snap = |live: &LiveLayout, index: &mut BTreeMap<NodeId, usize>| -> Vec<u64> {
        let l = live.layout();
        for p in &l.plots {
            let n = index.len();
            index.entry(p.node).or_insert(n);
        }
        let mut v = vec![NONE_POS; index.len()];
        for p in &l.plots {
            v[index[&p.node]] = (u64::from(p.col) << 32) | u64::from(p.row);
        }
        v
    };
    let mut snaps = vec![snap(r.live(), &mut index)];
    let mut causes: Vec<BTreeMap<usize, Why>> = Vec::new();
    for b in &h.commits {
        let mut dir: BTreeSet<NodeId> = BTreeSet::new();
        for c in b {
            match c {
                Change::Add(f, p) => {
                    module.insert(f.id, *p);
                    measures.insert(f.id, f.measure);
                }
                Change::Remove(id) => {
                    module.remove(id);
                    measures.remove(id);
                }
                Change::Rename { id, new_parent, .. } => {
                    if module.insert(*id, *new_parent) != Some(*new_parent) {
                        dir.insert(*id);
                    }
                }
                Change::Measure(id, m) => {
                    measures.insert(*id, *m);
                }
                Change::AddContainer(c, _) => {
                    let mut st = vec![c];
                    while let Some(s) = st.pop() {
                        for f in &s.files {
                            measures.insert(f.id, f.measure);
                            if module.insert(f.id, s.id).is_some() {
                                dir.insert(f.id);
                            }
                        }
                        st.extend(&s.children);
                    }
                }
            }
        }
        let rep = r
            .live()
            .clone()
            .apply(b)
            .unwrap_or_else(|e| panic!("commit {} refused: {e}", r.commit() + 1));
        r.step(b).expect("checked above");
        let mut why = BTreeMap::new();
        for m in &rep.moved {
            let (Some(a), Some(z)) = (m.from, m.to) else {
                continue;
            };
            if (a.0, a.1) == (z.0, z.1) {
                continue;
            }
            let w = if dir.contains(&m.node) {
                Why::Directory
            } else if a.2 == z.2 {
                Why::Carried
            } else {
                let ra = Rect {
                    col: a.0,
                    row: a.1,
                    w: a.2.side(),
                    h: a.2.side(),
                };
                let rz = Rect {
                    col: z.0,
                    row: z.1,
                    w: z.2.side(),
                    h: z.2.side(),
                };
                if ra.overlaps(rz) {
                    Why::Nudge
                } else {
                    Why::Bucket
                }
            };
            let n = index.len();
            if std::env::var_os("REPLAY_DEBUG").is_some() {
                eprintln!(
                    "commit {} file {} {:?} -> {:?} {}",
                    r.commit(),
                    m.node.0,
                    a,
                    z,
                    w as u8
                );
            }
            why.insert(*index.entry(m.node).or_insert(n), w);
        }
        causes.push(why);
        snaps.push(snap(r.live(), &mut index));
    }
    let secs = t.elapsed().as_secs_f64();
    // Files whose footprint is smaller than their size says (rule 3 hold).
    let held = r
        .live()
        .layout()
        .plots
        .iter()
        .filter(|p| Bucket::next(Some(p.bucket), measures[&p.node]) > p.bucket)
        .count();

    let mut split = Split {
        worst: [(0, 0); 3],
        over: [0; 3],
    };
    let n = h.commits.len();
    for i in 0..(n + 1).saturating_sub(window) {
        let (s, e) = (&snaps[i], &snaps[i + window]);
        let plots = s.iter().filter(|&&p| p != NONE_POS).count() as u64;
        let mut why: BTreeMap<usize, Why> = BTreeMap::new();
        for c in &causes[i..i + window] {
            for (&k, &w) in c {
                let e = why.entry(k).or_insert(w);
                *e = (*e).min(w);
            }
        }
        let mut counts = [0u64; 3];
        for (k, &at_start) in s.iter().enumerate() {
            if at_start == NONE_POS || e.get(k).is_none_or(|&p| p == NONE_POS || p == at_start) {
                continue;
            }
            let w = why.get(&k).copied().unwrap_or(Why::Carried);
            counts[0] += 1;
            if w != Why::Directory {
                counts[1] += 1;
                if w != Why::Nudge {
                    counts[2] += 1;
                }
            }
        }
        for j in 0..3 {
            let sh = (counts[j], plots);
            if worse(sh, split.worst[j]) || split.worst[j].1 == 0 {
                split.worst[j] = sh;
            }
            if counts[j] * 100 >= 2 * plots && plots > 0 {
                split.over[j] += 1;
            }
        }
    }
    (r.report().clone(), split, (r.live().annexes(), held), secs)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = check_args(&args) {
        usage(&e);
    }
    let h = if let Some(path) = value(&args, "--history") {
        read_history(path)
    } else if args.iter().any(|a| a == "--synthetic") {
        let p = HistoryParams {
            seed: number(&args, "--seed", 1),
            files: u32::try_from(number(&args, "--files", 20_000))
                .ok()
                .filter(|&n| n > 0)
                .unwrap_or_else(|| usage("--files must be 1 to 4294967295")),
            commits: u32::try_from(number(&args, "--commits", 500))
                .ok()
                .filter(|&n| n > 0)
                .unwrap_or_else(|| usage("--commits must be 1 to 4294967295")),
            ..HistoryParams::default()
        };
        let s = synthetic_history(&p);
        History {
            name: p.describe(),
            tree: s.tree,
            commits: s.commits,
        }
    } else {
        unreachable!("check_args requires one of them")
    };
    let rules: Vec<Growth> = value(&args, "--rules")
        .unwrap_or("sdd,push,parent,annex,hybrid:1")
        .split(',')
        .map(|s| Growth::parse(s).unwrap_or_else(|| usage(&format!("unknown rule {s}"))))
        .collect();
    let slacks: Vec<u64> = value(&args, "--slack")
        .unwrap_or("112")
        .split(',')
        .map(|s| {
            s.parse()
                .ok()
                .filter(|&v| v >= 100)
                .unwrap_or_else(|| usage("--slack takes hundredths, 100 or more"))
        })
        .collect();
    let window = number(&args, "--window", 100) as usize;
    if window == 0 {
        usage("--window must be 1 or more");
    }
    let twice = args.iter().any(|a| a == "--twice");

    let rule3s: Vec<Rule3> = value(&args, "--rule3")
        .unwrap_or("sdd")
        .split(',')
        .map(|s| Rule3::parse(s).unwrap_or_else(|| usage(&format!("unknown rule 3 variant {s}"))))
        .collect();

    println!("{}", h.name);
    println!(
        "| rule 4 | slack | rule 3 | gate: max share moved | windows >= 2% | without directory moves | windows >= 2% | without nudges too | file moves | in place | held at end | containers moved | annexes (made / live) | wasted start | wasted end | wasted max | extent start | extent end |"
    );
    println!(
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    );
    let pct = |s: (u64, u64)| {
        if s.1 == 0 {
            String::from("-")
        } else {
            format!(
                "{:.2}% ({} / {})",
                s.0 as f64 * 100.0 / s.1 as f64,
                s.0,
                s.1
            )
        }
    };
    for &slack in &slacks {
        for &rule3 in &rule3s {
            for &growth in &rules {
                let x = Rules {
                    growth,
                    slack,
                    rule3,
                };
                let (r, sp, annexes, secs) = run(&h, window, x);
                if twice {
                    let (again, sp2, a2, _) = run(&h, window, x);
                    assert!(
                        again == r && sp2 == sp && a2 == annexes,
                        "{} slack {slack}: two runs differ",
                        growth.name()
                    );
                }
                let gate = r.worst.map(|w| (w.share.num, w.share.den));
                assert_eq!(
                    gate.unwrap_or((0, 0)).0,
                    sp.worst[0].0,
                    "split matches the replay"
                );
                println!(
                    "| {} | {:.2} | {} | {} | {} / {} | {} | {} | {} | {} | {} | {} | {} | {} / {} | {:.1}% | {:.1}% | {:.1}% | {} x {} | {} x {} |",
                    growth.name(),
                    slack as f64 / 100.0,
                    rule3.name(),
                    pct(sp.worst[0]),
                    r.windows_over_budget,
                    r.windows,
                    pct(sp.worst[1]),
                    sp.over[1],
                    pct(sp.worst[2]),
                    r.moved,
                    r.resized_in_place,
                    annexes.1,
                    r.relocated,
                    annexes.0.0,
                    annexes.0.1,
                    r.wasted_start.share.percent(),
                    r.wasted_end.share.percent(),
                    r.wasted_max.share.percent(),
                    r.extent_start.0,
                    r.extent_start.1,
                    r.extent_end.0,
                    r.extent_end.1,
                );
                eprintln!(
                    "{} slack {slack} rule 3 {}: replay {secs:.2} s",
                    growth.name(),
                    rule3.name()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::check_args;

    fn check(a: &[&str]) -> Result<(), String> {
        check_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn good_arguments() {
        assert!(check(&["--synthetic"]).is_ok());
        assert!(check(&["--history", "h.txt", "--rules", "sdd,annex", "--twice"]).is_ok());
        assert!(
            check(&[
                "--synthetic",
                "--files",
                "5",
                "--commits",
                "9",
                "--seed",
                "2",
                "--slack",
                "112",
                "--rule3",
                "hold",
                "--window",
                "3",
            ])
            .is_ok()
        );
    }

    #[test]
    fn bad_arguments_are_errors() {
        for bad in [
            &[][..],
            &["--bogus"],
            &["--synthetic", "--bogus"],
            &["--synthetic", "--commits"],
            &["--synthetic", "--commits", "--twice"],
            &["--history"],
            &["--history", "a", "--synthetic"],
            &["--synthetic", "extra"],
            &["--synthetic", "--seed", "1", "--seed", "2"],
        ] {
            assert!(check(bad).is_err(), "{bad:?}");
        }
    }
}
