//! Times single file changes on a large live layout (story #90: one change in
//! a 1,000,000-plot layout under 1 ms).
//!
//! `cargo run --release -p atlas-layout --example live_change -- [--files N] [--changes N] [--seed S]`
//!
//! Builds a seeded tree of at least about `--files` files (default 1,000,000; districts
//! of 200 modules of 1 to 39 files), surveys it, builds a `LiveLayout`, then
//! applies `--changes` random changes (default 20,000: 30% add, 25% remove,
//! 30% measure, 15% rename, half of those to another module), timing each.

#[path = "../tests/common/tree.rs"]
mod tree;

use std::time::Instant;

use atlas_core::NodeId;
use atlas_layout::{Change, ChangeError, FileIn, LiveLayout, Measure, survey};
use tree::{Rng, lines};

fn arg(args: &[String], name: &str, default: u64) -> u64 {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map_or(default, |v| v.parse().expect("a number"))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let files = arg(&args, "--files", 1_000_000);
    let changes = arg(&args, "--changes", 20_000) as usize;
    let seed = arg(&args, "--seed", 1);

    let modules_per_district = 200u32;
    let per_module = 20u32;
    // Module sizes are random around `per_module`: one district of margin so
    // the default really reaches 1,000,000 plots.
    let districts = files.div_ceil(u64::from(modules_per_district * per_module)) as u32 + 1;
    let t0 = Instant::now();
    let tree = tree::tree(districts, modules_per_district, per_module, seed);
    let layout = survey(&tree);
    let t_survey = t0.elapsed();
    let t1 = Instant::now();
    let mut live = LiveLayout::from_layout(layout, &tree).expect("valid survey");
    let t_build = t1.elapsed();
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
    let mut ids: Vec<NodeId> = live.layout().plots.iter().map(|p| p.node).collect();
    let mut next = ids.iter().map(|i| i.0).max().unwrap_or(0) + 1;
    let mut rng = Rng(seed ^ 0x00C0_FFEE);
    let names = ["add", "remove", "measure", "rename"];
    let mut times: [Vec<u128>; 4] = Default::default();
    let mut refused = 0usize;
    for _ in 0..changes {
        let roll = rng.below(100);
        let (kind, change, idx) = if roll < 30 || ids.is_empty() {
            let (parent, path) = &modules[rng.below(modules.len() as u64) as usize];
            let id = NodeId(next);
            next += 1;
            let f = FileIn {
                id,
                measure: Measure::Lines(lines(&mut rng)),
                first_commit: rng.below(60) as i64,
                path: format!("{path}/n{}", id.0).into_bytes(),
            };
            (0, Change::Add(f, *parent), None)
        } else {
            let i = rng.below(ids.len() as u64) as usize;
            let id = ids[i];
            match roll {
                30..=54 => (1, Change::Remove(id), Some(i)),
                55..=84 => (
                    2,
                    Change::Measure(id, Measure::Lines(lines(&mut rng))),
                    None,
                ),
                _ => {
                    let (parent, path) = if rng.below(2) == 0 {
                        let p = live.plot(id).unwrap().parent;
                        (p, String::from("same"))
                    } else {
                        modules[rng.below(modules.len() as u64) as usize].clone()
                    };
                    let new_path = format!("{path}/r{}", rng.below(1_000_000)).into_bytes();
                    let c = Change::Rename {
                        id,
                        new_path,
                        new_parent: parent,
                    };
                    (3, c, None)
                }
            }
        };
        let added = if let Change::Add(f, _) = &change {
            Some(f.id)
        } else {
            None
        };
        let t = Instant::now();
        let r = live.apply_file(change);
        times[kind].push(t.elapsed().as_nanos());
        match r {
            Ok(_) => {
                if let Some(id) = added {
                    ids.push(id);
                }
                if let Some(i) = idx {
                    ids.swap_remove(i);
                }
            }
            Err(ChangeError::NoRoom { .. }) => refused += 1,
            Err(e) => panic!("unexpected error: {e}"),
        }
    }

    println!("changes {changes}, refused (no room) {refused}");
    println!("kind      count   median_us   p99_us   max_us");
    let mut all: Vec<u128> = Vec::new();
    for (k, v) in times.iter_mut().enumerate() {
        all.extend_from_slice(v);
        print_row(names[k], v);
    }
    print_row("all", &mut all);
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
