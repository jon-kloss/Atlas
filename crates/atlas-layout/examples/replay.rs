//! Replays a seeded synthetic history with the rules for change in force
//! (annex and hold, decision 0030) and prints the stability report (story
//! #94): the share of every move and the gate share, which leaves out files
//! the history moves to another directory (SDD 20 and 23.3), judged on the
//! gate share. It is an early indicator, not a gate result: the gate runs on
//! real histories (#96).
//!
//! `cargo run --release -p atlas-layout --example replay -- [--files N] [--commits N] [--seed S] [--window N]`
//!
//! Defaults: 20,000 files, 500 commits, seed 1, window 100.

use std::time::Instant;

use atlas_layout::{GATE_WINDOW, HistoryParams, Replay, synthetic_history};

/// The options.
#[derive(Debug, PartialEq)]
struct Opts {
    seed: u64,
    files: u32,
    commits: u32,
    window: u32,
}

/// Parses the arguments after the program name. An unknown flag, a flag
/// given twice, a missing value, or a value that is not a number (or not 1
/// to `u32::MAX` where it must be positive) is an error.
fn parse_args(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        seed: 1,
        files: 20_000,
        commits: 500,
        window: GATE_WINDOW as u32,
    };
    let mut seen: Vec<&str> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        if !matches!(flag, "--seed" | "--files" | "--commits" | "--window") {
            return Err(if flag.starts_with("--") {
                format!("unknown flag {flag}")
            } else {
                format!("unexpected argument {flag}")
            });
        }
        if seen.contains(&flag) {
            return Err(format!("{flag} given twice"));
        }
        seen.push(flag);
        let v = it.next().ok_or_else(|| format!("{flag} needs a number"))?;
        let n: u64 = v
            .parse()
            .map_err(|_| format!("{flag} needs a whole number, got {v}"))?;
        if flag == "--seed" {
            o.seed = n;
            continue;
        }
        let n = match u32::try_from(n) {
            Ok(0) | Err(_) => return Err(format!("{flag} must be 1 to {}", u32::MAX)),
            Ok(n) => n,
        };
        match flag {
            "--files" => o.files = n,
            "--commits" => o.commits = n,
            _ => o.window = n,
        }
    }
    Ok(o)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let o = parse_args(&args).unwrap_or_else(|e| {
        eprintln!(
            "replay: {e}\nusage: replay [--files N] [--commits N] [--seed S] [--window N] (N >= 1)"
        );
        std::process::exit(2)
    });
    let p = HistoryParams {
        seed: o.seed,
        files: o.files,
        commits: o.commits,
        ..HistoryParams::default()
    };
    let window = o.window as usize;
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
    let (made, holding) = r.live().annexes();
    let a = r.live().annex_report();
    println!(
        "annexes: {made} made, {holding} at the end, {} containers with more than one, {} of {} container cells",
        a.containers_over_one(),
        a.annex_area,
        a.container_area
    );
    println!(
        "files drawn smaller than their size: {} of {}",
        r.live().held_count(),
        r.live().plot_count()
    );
    // Timings go to stderr so the report on stdout repeats exactly.
    eprintln!(
        "generate {:.2} s, survey {:.2} s, replay {:.2} s",
        t_gen.as_secs_f64(),
        t_survey.as_secs_f64(),
        t_replay.as_secs_f64()
    );
}

#[cfg(test)]
mod tests {
    use super::{Opts, parse_args};

    fn parse(a: &[&str]) -> Result<Opts, String> {
        parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn defaults_and_good_values() {
        assert_eq!(
            parse(&[]).unwrap(),
            Opts {
                seed: 1,
                files: 20_000,
                commits: 500,
                window: 100
            }
        );
        let o = parse(&[
            "--files",
            "5",
            "--commits",
            "7",
            "--seed",
            "0",
            "--window",
            "3",
        ])
        .unwrap();
        assert_eq!((o.files, o.commits, o.seed, o.window), (5, 7, 0, 3));
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        for bad in [
            &["--bogus"][..],
            &["--commits"],
            &["--commits", "x"],
            &["--commits", "0"],
            &["--files", "-1"],
            &["--files", "4294967296"],
            &["--window", "0"],
            &["--seed"],
            &["--seed", "99999999999999999999"],
            &["--seed", "1", "--seed", "2"],
            &["extra"],
            &["--files", "5", "--bogus", "1"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
    }
}
