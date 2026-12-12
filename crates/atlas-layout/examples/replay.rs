//! Replays a seeded synthetic history and prints the stability report
//! (story #94). The share it prints is an early indicator, not a gate
//! result: the gate runs on real histories (#96).
//!
//! `cargo run --release -p atlas-layout --example replay -- [--files N] [--commits N] [--seed S] [--window N]`
//!
//! Defaults: 20,000 files, 500 commits, seed 1, window 100.

use std::time::Instant;

use atlas_layout::{GATE_WINDOW, HistoryParams, Replay, synthetic_history};

fn arg(args: &[String], name: &str, default: u64) -> u64 {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map_or(default, |v| {
            v.parse()
                .unwrap_or_else(|_| usage(&format!("{name} needs a number")))
        })
}

fn usage(why: &str) -> ! {
    eprintln!("{why}\nusage: replay [--files N] [--commits N] [--seed S] [--window N] (N >= 1)");
    std::process::exit(2)
}

fn positive_u32(args: &[String], name: &str, default: u64) -> u32 {
    match u32::try_from(arg(args, name, default)) {
        Ok(0) | Err(_) => usage(&format!("{name} must be 1 to {}", u32::MAX)),
        Ok(n) => n,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let p = HistoryParams {
        seed: arg(&args, "--seed", 1),
        files: positive_u32(&args, "--files", 20_000),
        commits: positive_u32(&args, "--commits", 500),
        ..HistoryParams::default()
    };
    let window = positive_u32(&args, "--window", GATE_WINDOW as u64) as usize;
    println!("{}", p.describe());

    let t0 = Instant::now();
    let h = synthetic_history(&p);
    let t_gen = t0.elapsed();
    let t1 = Instant::now();
    let mut r = Replay::new(&h.tree, window).expect("the survey builds a live layout");
    let t_survey = t1.elapsed();
    let t2 = Instant::now();
    for batch in &h.commits {
        if let Err(e) = r.step(batch) {
            panic!("commit {} refused: {e}", r.commit() + 1);
        }
    }
    let t_replay = t2.elapsed();
    print!("{}", r.report());
    // Timings go to stderr so the report on stdout repeats exactly.
    eprintln!(
        "generate {:.2} s, survey {:.2} s, replay {:.2} s",
        t_gen.as_secs_f64(),
        t_survey.as_secs_f64(),
        t_replay.as_secs_f64()
    );
}
