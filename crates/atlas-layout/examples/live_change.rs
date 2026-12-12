//! Times changes on a large live layout (story #90: one change in a
//! 1,000,000-plot layout under 1 ms; story #91: a batch of 1,000 changes
//! under 50 ms).
//!
//! `cargo run --release -p atlas-layout --example live_change -- [--files N] [--changes N] [--batches N] [--batch-size N] [--seed S] [--growth annex|sdd|push|parent|hybrid:N] [--rule3 hold|sdd|nudge]`
//!
//! Builds a seeded tree of at least about `--files` files (default 1,000,000; districts
//! of 200 modules of 1 to 39 files), surveys it, builds a `LiveLayout`, then
//! applies `--changes` random changes one per batch (default 20,000: 30% add,
//! 25% remove, 30% measure, 15% rename, half of those to another module),
//! timing each, and then `--batches` batches (default 20) of `--batch-size`
//! random changes (default 1,000), each file named once per batch, timing
//! each batch. Every change goes through `LiveLayout::apply`, so rule 4
//! makes room and nothing is refused. Rows `relocate` and `city` time the
//! single changes where rule 4 moved a container or the city grew.
//! `--growth` and `--rule3` pick the rules for a full container and for a
//! file that cannot grow in place: the defaults, `annex` and `hold`, are SDD
//! 4.3 rules 4 and 3 (decision 0030); the others are the candidates of spike
//! #178, kept only to reproduce its report.

#[path = "../tests/common/tree.rs"]
mod tree;

use std::time::Instant;

use atlas_core::NodeId;
use std::collections::BTreeSet;

use atlas_layout::{BatchReport, Change, FileIn, Growth, LiveLayout, Measure, Rule3, survey};
use tree::{Rng, lines};

/// Far beyond what fits in memory; keeps the district count inside `u32`.
const MAX_FILES: u64 = 1_000_000_000;

const USAGE: &str = "usage: live_change [--files N] [--changes N] [--batches N] [--batch-size N] [--seed S] [--growth annex|sdd|push|parent|hybrid:N] [--rule3 hold|sdd|nudge]";

/// The options, each a non-negative whole number.
#[derive(Debug, PartialEq)]
struct Opts {
    files: u64,
    changes: usize,
    seed: u64,
    batches: usize,
    batch_size: usize,
    growth: Growth,
    rule3: Rule3,
}

/// Parse the arguments after the program name. Any unknown flag, extra
/// argument, missing value or value that is not a number is an error.
fn parse_args(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        files: 1_000_000,
        changes: 20_000,
        seed: 1,
        batches: 20,
        batch_size: 1_000,
        growth: Growth::default(),
        rule3: Rule3::default(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        if !matches!(
            flag,
            "--files"
                | "--changes"
                | "--seed"
                | "--batches"
                | "--batch-size"
                | "--growth"
                | "--rule3"
        ) {
            return Err(if flag.starts_with("--") {
                format!("unknown flag {flag}")
            } else {
                format!("unexpected argument {flag}")
            });
        }
        if flag == "--growth" {
            let v = it.next().ok_or("--growth needs a rule name")?;
            o.growth = Growth::parse(v).ok_or_else(|| format!("unknown growth rule {v}"))?;
            continue;
        }
        if flag == "--rule3" {
            let v = it.next().ok_or("--rule3 needs a rule name")?;
            o.rule3 = Rule3::parse(v).ok_or_else(|| format!("unknown rule 3 variant {v}"))?;
            continue;
        }
        let v = it.next().ok_or_else(|| format!("{flag} needs a number"))?;
        let n: u64 = v
            .parse()
            .map_err(|_| format!("{flag} needs a whole number, got {v}"))?;
        let as_usize = |n: u64| usize::try_from(n).map_err(|_| format!("{flag} is too large: {n}"));
        match flag {
            "--files" if n > MAX_FILES => {
                return Err(format!("--files is above the maximum of {MAX_FILES}"));
            }
            "--files" => o.files = n,
            "--changes" => o.changes = as_usize(n)?,
            "--seed" => o.seed = n,
            "--batches" => o.batches = as_usize(n)?,
            _ => o.batch_size = as_usize(n)?,
        }
    }
    Ok(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Opts {
        files,
        changes,
        seed,
        batches,
        batch_size,
        growth,
        rule3,
    } = parse_args(&args).unwrap_or_else(|e| {
        eprintln!("live_change: {e}\n{USAGE}");
        std::process::exit(2);
    });

    let modules_per_district = 200u32;
    let per_module = 20u32;
    // Module sizes are random around `per_module`: one district of margin so
    // the default really reaches 1,000,000 plots.
    let districts = files.div_ceil(u64::from(modules_per_district * per_module)) as u32 + 1;
    let t0 = Instant::now();
    let tree = tree::tree(districts, modules_per_district, per_module, seed);
    let layout = survey(&tree);
    let t_survey = t0.elapsed();
    let rss0 = rss_kib();
    let t1 = Instant::now();
    let mut live = LiveLayout::from_layout(layout, &tree).expect("valid survey");
    let t_build = t1.elapsed();
    live.set_growth(growth);
    live.set_rule3(rule3);
    println!("rules: rule 4 {}, rule 3 {}", growth.name(), rule3.name());
    // The layout moved into the live layout, so the difference is roughly
    // the live layout's own state (maps, occupancy bitmaps, order keys).
    match (rss0, rss_kib()) {
        (Some(a), Some(b)) => println!(
            "resident memory: {:.0} MiB before LiveLayout::from_layout, {:.0} MiB after",
            a as f64 / 1024.0,
            b as f64 / 1024.0
        ),
        _ => println!("resident memory: not available on this system"),
    }
    println!(
        "plots {}, containers {}, survey {:.2} s, LiveLayout::from_layout {:.2} s",
        live.plot_count(),
        live.layout().containers.len(),
        t_survey.as_secs_f64(),
        t_build.as_secs_f64()
    );

    let modules: Vec<(NodeId, String)> = tree
        .children
        .iter()
        .flat_map(|d| d.children.iter())
        .map(|m| (m.id, String::from_utf8(m.path.clone()).unwrap()))
        .collect();
    let mut g = Gen {
        ids: live.layout().plots.iter().map(|p| p.node).collect(),
        last_pick: None,
        next: 0,
        modules,
        rng: Rng(seed ^ 0x00C0_FFEE),
    };
    g.next = g.ids.iter().map(|i| i.0).max().unwrap_or(0) + 1;
    let names = ["add", "remove", "measure", "rename"];
    let mut times: [Vec<u128>; 4] = Default::default();
    // Changes where rule 4 moved a container, and those where the city grew.
    let mut relocating: Vec<u128> = Vec::new();
    let mut city: Vec<u128> = Vec::new();
    let mut totals = Totals::default();
    for _ in 0..changes {
        let (kind, change) = g.change(&live, &mut BTreeSet::new());
        let t = Instant::now();
        let r = live.apply(std::slice::from_ref(&change));
        let ns = t.elapsed().as_nanos();
        times[kind].push(ns);
        let r = r.unwrap_or_else(|e| panic!("refused: {e}"));
        if !r.relocated.is_empty() {
            relocating.push(ns);
        }
        if r.city_grew {
            city.push(ns);
        }
        g.applied(&[change], &r);
        totals.add(&r);
    }

    println!("single changes {changes}, refused 0");
    totals.print();
    println!("kind      count   median_us   p99_us   max_us");
    let mut all: Vec<u128> = Vec::new();
    for (k, v) in times.iter_mut().enumerate() {
        all.extend_from_slice(v);
        print_row(names[k], v);
    }
    print_row("all", &mut all);
    print_row("relocate", &mut relocating);
    print_row("city", &mut city);

    let mut batch_times = Vec::new();
    let mut totals = Totals::default();
    for _ in 0..batches {
        let mut used = BTreeSet::new();
        let batch: Vec<Change> = (0..batch_size)
            .map(|_| g.change(&live, &mut used).1)
            .collect();
        let t = Instant::now();
        let r = live.apply(&batch);
        batch_times.push(t.elapsed().as_nanos());
        let r = r.unwrap_or_else(|e| panic!("refused: {e}"));
        g.applied(&batch, &r);
        totals.add(&r);
    }
    if batches > 0 {
        println!(
            "batches {batches} of {batch_size} changes, plots now {}",
            live.plot_count()
        );
        totals.print();
        println!("          count   median_us   p99_us   max_us");
        print_row("batch", &mut batch_times);
    }
    let (made, live_annexes) = live.annexes();
    println!(
        "annexes made {made}, holding files {live_annexes}; files held below their size {}",
        live.held_count()
    );
}

/// Random changes over the live files and modules.
struct Gen {
    ids: Vec<NodeId>,
    /// Index in `ids` of the file the last change named.
    last_pick: Option<usize>,
    next: u64,
    modules: Vec<(NodeId, String)>,
    rng: Rng,
}

impl Gen {
    /// A random change naming no file in `used`; adds its file to `used`.
    fn change(&mut self, live: &LiveLayout, used: &mut BTreeSet<NodeId>) -> (usize, Change) {
        loop {
            let roll = self.rng.below(100);
            if roll < 30 || self.ids.is_empty() {
                let (parent, path) =
                    &self.modules[self.rng.below(self.modules.len() as u64) as usize];
                let id = NodeId(self.next);
                self.next += 1;
                let f = FileIn {
                    id,
                    measure: Measure::Lines(lines(&mut self.rng)),
                    first_commit: self.rng.below(60) as i64,
                    path: format!("{path}/n{}", id.0).into_bytes(),
                };
                return (0, Change::Add(f, *parent));
            }
            let i = self.rng.below(self.ids.len() as u64) as usize;
            let id = self.ids[i];
            if !used.insert(id) {
                continue;
            }
            self.last_pick = Some(i);
            return match roll {
                30..=54 => (1, Change::Remove(id)),
                55..=84 => (2, Change::Measure(id, Measure::Lines(lines(&mut self.rng)))),
                _ => {
                    let (parent, path) = if self.rng.below(2) == 0 {
                        (
                            live.owner(live.plot(id).unwrap().parent),
                            String::from("same"),
                        )
                    } else {
                        self.modules[self.rng.below(self.modules.len() as u64) as usize].clone()
                    };
                    let new_path = format!("{path}/r{}", self.rng.below(1_000_000)).into_bytes();
                    let c = Change::Rename {
                        id,
                        new_path,
                        new_parent: parent,
                    };
                    (3, c)
                }
            };
        }
    }

    /// Keeps the lists of live files and modules in step with a batch.
    fn applied(&mut self, batch: &[Change], r: &BatchReport) {
        let removed: BTreeSet<NodeId> = batch
            .iter()
            .filter_map(|c| match c {
                Change::Remove(id) => Some(*id),
                _ => None,
            })
            .collect();
        // One removal (the usual case) by position, so a single change does
        // not scan a million ids; a batch rebuilds the list once.
        if removed.len() == 1 {
            let gone = removed.first().expect("one id");
            match self.last_pick {
                Some(i) if self.ids.get(i) == Some(gone) => {
                    self.ids.swap_remove(i);
                }
                _ => self.ids.retain(|id| id != gone),
            }
        } else if !removed.is_empty() {
            self.ids.retain(|id| !removed.contains(id));
        }
        self.ids.extend(batch.iter().filter_map(|c| match c {
            Change::Add(f, _) => Some(f.id),
            _ => None,
        }));
        if !r.removed.is_empty() {
            self.modules.retain(|(m, _)| !r.removed.contains(m));
        }
    }
}

/// What rule 4 did over a run.
#[derive(Default)]
struct Totals {
    moved: usize,
    grown: usize,
    relocated: usize,
    removed: usize,
    city_grew: usize,
}

impl Totals {
    fn add(&mut self, r: &BatchReport) {
        self.moved += r.moved.len();
        self.grown += r.grown.len();
        self.relocated += r.relocated.len();
        self.removed += r.removed.len();
        self.city_grew += usize::from(r.city_grew);
    }

    fn print(&self) {
        println!(
            "plots reported {}, containers grown {}, relocated {}, removed {}, city grew {} times",
            self.moved, self.grown, self.relocated, self.removed, self.city_grew
        );
    }
}

fn print_row(name: &str, v: &mut [u128]) {
    if v.is_empty() {
        return;
    }
    v.sort_unstable();
    let us = |ns: u128| ns as f64 / 1000.0;
    let p = |q: usize| v[(v.len() - 1) * q / 100];
    println!(
        "{name:<8} {:>6} {:>11.2} {:>8.2} {:>8.2}",
        v.len(),
        us(p(50)),
        us(p(99)),
        us(v[v.len() - 1])
    );
}

/// Resident memory of this process in KiB, from `/proc` (Linux only).
fn rss_kib() -> Option<u64> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = s.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{Opts, parse_args};

    fn parse(a: &[&str]) -> Result<Opts, String> {
        parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn defaults_and_good_values() {
        let d = parse(&[]).unwrap();
        assert_eq!(
            (d.files, d.changes, d.batches, d.batch_size),
            (1_000_000, 20_000, 20, 1_000)
        );
        let o = parse(&[
            "--files",
            "5",
            "--batches",
            "0",
            "--batch-size",
            "7",
            "--seed",
            "9",
        ])
        .unwrap();
        assert_eq!((o.files, o.batches, o.batch_size, o.seed), (5, 0, 7, 9));
        assert_eq!(d.growth, atlas_layout::Growth::Annex);
        assert_eq!(d.rule3, atlas_layout::Rule3::Hold);
        assert_eq!(
            parse(&["--rule3", "sdd"]).unwrap().rule3,
            atlas_layout::Rule3::Sdd
        );
        let g = parse(&["--growth", "hybrid:2"]).unwrap();
        assert_eq!(g.growth, atlas_layout::Growth::Hybrid { per_mille: 2 });
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        for bad in [
            &["--files", "x"][..],
            &["--files", "-1"],
            &["--files", "1000000001"],
            &["--files", "99999999999999999999"],
            &["--bogus"],
            &["--seed"],
            &["--batches", "x"],
            &["--batch-size", "x"],
            &["--batch-size"],
            &["extra"],
            &["--files", "5", "--bogus", "1"],
            &["--growth"],
            &["--growth", "sideways"],
            &["--growth", "hybrid:x"],
            &["--rule3"],
            &["--rule3", "sideways"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
