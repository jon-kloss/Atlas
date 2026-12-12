//! Floor strips (#99): encoding by hand, the cap, the allocator, lookups,
//! lit floors and determinism.

use atlas_core::NodeId;
use atlas_scene::floors::{
    CLASS_BREAK, GAP, LIT, MAX_FLOORS, MEMBER, MERGED, end_of, flags_of, split,
};
use atlas_scene::{FloorTable, SymbolIn};

fn sym(n: u64, a: u32, b: u32, parent: Option<u32>) -> SymbolIn {
    SymbolIn {
        node: NodeId(n),
        start_line: a,
        end_line: b,
        parent_class: parent,
    }
}

fn strip_words(t: &FloorTable, strip: u32) -> Vec<u32> {
    let (o, c) = split(strip);
    t.words()[o..o + c].to_vec()
}

#[test]
fn no_symbols_means_no_strip() {
    let mut t = FloorTable::new();
    assert_eq!(t.insert(1, &[], 100), Ok(0));
    assert_eq!(t.strip_of(1), 0);
    assert_eq!(t.floor_at(0, 0.5), None);
    assert_eq!(t.symbol_of(1, 0), None);
}

#[test]
fn hand_worked_encoding() {
    // 100 lines: three functions of 20, 30 and 50 lines, no gaps.
    let mut t = FloorTable::new();
    let s = t
        .insert(
            7,
            &[
                sym(1, 1, 20, None),
                sym(2, 21, 50, None),
                sym(3, 51, 100, None),
            ],
            100,
        )
        .unwrap();
    let w = strip_words(&t, s);
    assert_eq!(
        w.iter().map(|&x| end_of(x)).collect::<Vec<_>>(),
        [13107, 32768, 65535]
    );
    assert!(w.iter().all(|&x| flags_of(x) == 0));
    assert_eq!(t.symbol_of(7, 0), Some(NodeId(1)));
    assert_eq!(t.symbol_of(7, 2), Some(NodeId(3)));
    assert_eq!(t.symbol_of(7, 3), None);
}

#[test]
fn class_with_three_methods() {
    let mut t = FloorTable::new();
    let syms = [
        sym(1, 1, 31, None),
        sym(2, 2, 11, Some(0)),
        sym(3, 12, 21, Some(0)),
        sym(4, 22, 31, Some(0)),
        sym(5, 32, 40, None),
    ];
    let s = t.insert(1, &syms, 40).unwrap();
    let f: Vec<u32> = strip_words(&t, s).into_iter().map(flags_of).collect();
    // header (1 line, class break), gap-free members, then the next function
    // after the group carries a break too.
    assert_eq!(f, [CLASS_BREAK, MEMBER, MEMBER, MEMBER, CLASS_BREAK]);
    assert_eq!(t.symbol_of(1, 0), Some(NodeId(1)));
    assert_eq!(t.symbol_of(1, 3), Some(NodeId(4)));
}

#[test]
fn fractions_strictly_increase_and_end_at_the_top() {
    let mut t = FloorTable::new();
    // One huge symbol and many one-line ones: the small ones must not collapse.
    let mut syms = vec![sym(1, 1, 1_000_000, None)];
    syms.extend((0..100).map(|i| sym(10 + i as u64, 1_000_001 + i, 1_000_001 + i, None)));
    let s = t.insert(1, &syms, 1_000_100).unwrap();
    let e: Vec<u32> = strip_words(&t, s).into_iter().map(end_of).collect();
    assert!(e.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(*e.last().unwrap(), 65535);
}

#[test]
fn gaps_are_bands_when_long_and_absorbed_when_short() {
    let mut t = FloorTable::new();
    // 10 lines of imports, a function, a 2-line hole, a function, 20 lines of tail.
    let syms = [sym(1, 11, 30, None), sym(2, 33, 40, None)];
    let s = t.insert(1, &syms, 60).unwrap();
    let f: Vec<u32> = strip_words(&t, s).into_iter().map(flags_of).collect();
    assert_eq!(f, [GAP, 0, 0, GAP]);
    // The 2-line hole belongs to the first function: 20 + 2 = 22 of 60 lines.
    let e: Vec<u32> = strip_words(&t, s).into_iter().map(end_of).collect();
    assert_eq!(e[1], ((32u64 * 65535 + 30) / 60) as u32);
    assert_eq!(t.symbol_of(1, 0), None);
    assert_eq!(t.symbol_of(1, 1), Some(NodeId(1)));
}

#[test]
fn nested_symbols_are_not_floors() {
    let mut t = FloorTable::new();
    // A function inside a function.
    let syms = [
        sym(1, 1, 20, None),
        sym(2, 5, 8, None),
        sym(3, 21, 30, None),
    ];
    let s = t.insert(1, &syms, 30).unwrap();
    assert_eq!(split(s).1, 2);
}

#[test]
fn three_hundred_symbols_merge_to_the_cap_keeping_the_largest() {
    let mut t = FloorTable::new();
    let mut syms = Vec::new();
    let mut line = 1u32;
    for i in 0..300u32 {
        // Every 50th symbol is big (1000 lines), the others 3 to 12 lines.
        let len = if i % 50 == 7 { 1000 } else { 3 + i % 10 };
        syms.push(sym(u64::from(i) + 1, line, line + len - 1, None));
        line += len;
    }
    let s = t.insert(1, &syms, line - 1).unwrap();
    let (_, count) = split(s);
    assert!(count <= MAX_FLOORS && count > 200, "{count}");
    let w = strip_words(&t, s);
    assert!(w.iter().any(|&x| flags_of(x) & MERGED != 0));
    // Each big symbol still has a band of its own, with its own node.
    for i in [7u64, 57, 107, 157, 207, 257] {
        let floor = (0..count as u32)
            .find(|&f| t.symbol_of(1, f) == Some(NodeId(i + 1)))
            .unwrap_or_else(|| panic!("symbol {i} lost"));
        assert_eq!(flags_of(w[floor as usize]) & MERGED, 0);
    }
    let e: Vec<u32> = w.iter().map(|&x| end_of(x)).collect();
    assert!(e.windows(2).all(|p| p[0] < p[1]) && *e.last().unwrap() == 65535);
}

#[test]
fn ten_thousand_functions_still_draw() {
    let mut t = FloorTable::new();
    let syms: Vec<SymbolIn> = (0..10_000u32)
        .map(|i| sym(u64::from(i) + 1, i * 5 + 1, i * 5 + 5, None))
        .collect();
    let s = t.insert(1, &syms, 50_000).unwrap();
    assert_eq!(split(s).1, MAX_FLOORS);
}

fn district(first_file: u32, files: u32, symbols: u32) -> Vec<(u32, Vec<SymbolIn>, u32)> {
    (0..files)
        .map(|i| {
            let n = 1 + (i * 7 + symbols) % 20;
            let syms = (0..n)
                .map(|k| sym(u64::from(k) + 1, k * 10 + 1, k * 10 + 10, None))
                .collect();
            (first_file + i, syms, n * 10)
        })
        .collect()
}

#[test]
fn load_and_unload_cycles_reuse_space() {
    let mut t = FloorTable::new();
    let d = district(0, 2000, 3);
    let load = |t: &mut FloorTable| {
        for (f, s, n) in &d {
            t.insert(*f, s, *n).unwrap();
        }
    };
    load(&mut t);
    let size = t.len();
    for _ in 0..100 {
        t.remove_all(d.iter().map(|x| x.0));
        load(&mut t);
    }
    assert_eq!(t.len(), size);
    assert_eq!(t.strip_count(), 2000);
}

#[test]
fn replacing_a_strip_frees_the_old_one() {
    let mut t = FloorTable::new();
    let a: Vec<SymbolIn> = (0..5)
        .map(|k| sym(k + 1, k as u32 * 10 + 1, k as u32 * 10 + 10, None))
        .collect();
    for _ in 0..50 {
        t.insert(1, &a, 50).unwrap();
    }
    assert!(t.len() < 20);
}

#[test]
fn floor_at_round_trips_every_band() {
    let mut t = FloorTable::new();
    let syms = [
        sym(1, 1, 10, None),
        sym(2, 11, 40, None),
        sym(3, 41, 50, None),
    ];
    let s = t.insert(1, &syms, 50).unwrap();
    assert_eq!(t.floor_at(s, 0.0), Some(0));
    assert_eq!(t.floor_at(s, 0.1), Some(0));
    assert_eq!(t.floor_at(s, 0.5), Some(1));
    assert_eq!(t.floor_at(s, 0.95), Some(2));
    assert_eq!(t.floor_at(s, 1.0), Some(2));
    assert_eq!(t.floor_at(s, 1.5), None);
    assert_eq!(t.floor_at(s, f32::NAN), None);
    // The middle of every band maps back to it.
    let w = strip_words(&t, s);
    let mut start = 0.0f32;
    for (i, &x) in w.iter().enumerate() {
        let end = end_of(x) as f32 / 65535.0;
        assert_eq!(t.floor_at(s, (start + end) / 2.0), Some(i as u32));
        start = end;
    }
}

#[test]
fn lit_floors_cost_a_few_words() {
    let mut t = FloorTable::new();
    let syms: Vec<SymbolIn> = (0..10u32)
        .map(|k| sym(u64::from(k) + 1, k * 10 + 1, k * 10 + 10, None))
        .collect();
    let s = t.insert(1, &syms, 100).unwrap();
    let (o, _) = split(s);
    let d = t.set_lit(1, &[3, 4]);
    assert_eq!((d.offset as usize, d.words.len()), (o + 3, 2));
    assert!(d.words.iter().all(|&x| flags_of(x) & LIT != 0));
    // Same set again: nothing changed.
    assert!(t.set_lit(1, &[3, 4]).is_empty());
    // Move the highlight: the diff spans the old and the new floor.
    let d = t.set_lit(1, &[4, 6]);
    assert_eq!((d.offset as usize, d.words.len()), (o + 3, 4));
    assert_eq!(flags_of(t.words()[o + 3]) & LIT, 0);
    assert_ne!(flags_of(t.words()[o + 6]) & LIT, 0);
    assert!(t.set_lit(1, &[]).words.len() == 3);
    assert!(t.set_lit(99, &[1]).is_empty());
}

#[test]
fn take_diff_covers_what_was_written() {
    let mut t = FloorTable::new();
    assert!(t.take_diff().is_none());
    let a = t.insert(1, &[sym(1, 1, 10, None)], 10).unwrap();
    let b = t
        .insert(2, &[sym(2, 1, 5, None), sym(3, 6, 10, None)], 10)
        .unwrap();
    let d = t.take_diff().unwrap();
    assert_eq!(d.offset as usize, split(a).0);
    assert_eq!(d.offset as usize + d.words.len(), split(b).0 + 2);
    assert_eq!(
        &d.words[..],
        &t.words()[d.offset as usize..][..d.words.len()]
    );
    assert!(t.take_diff().is_none());
}

#[test]
fn building_is_deterministic() {
    let d = district(0, 300, 5);
    let run = || {
        let mut t = FloorTable::new();
        for (f, s, n) in &d {
            t.insert(*f, s, *n).unwrap();
        }
        t.words().to_vec()
    };
    assert_eq!(run(), run());
}

/// Table size for 1,000,000 files with a median of 12 symbols.
/// `cargo test --release -p atlas-scene --test floors -- --ignored --nocapture`
#[test]
#[ignore = "timing and size at 1,000,000 files"]
fn table_size_at_a_million_files() {
    let mut t = FloorTable::new();
    let start = std::time::Instant::now();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for f in 0..1_000_000u32 {
        // Log-uniform, median 12, 6 to 24 symbols (mean about 13).
        let r = (next() % 10_000) as f64 / 10_000.0;
        let n = (12.0 * 2f64.powf(2.0 * r - 1.0)).round() as u32;
        let mut line = 1;
        let syms: Vec<SymbolIn> = (0..n)
            .map(|k| {
                let len = 3 + (next() % 30) as u32;
                let s = sym(u64::from(k) + 1, line, line + len - 1, None);
                line += len + (next() % 3) as u32;
                s
            })
            .collect();
        t.insert(f, &syms, line).unwrap();
    }
    let (w, n) = t.bytes();
    println!(
        "1,000,000 files: {} strips, words {:.1} MB, symbol side table {:.1} MB, {:?}",
        t.strip_count(),
        w as f64 / 1e6,
        n as f64 / 1e6,
        start.elapsed()
    );
    assert!(w < 64_000_000);
}

#[test]
fn node_zero_and_bad_strips_are_safe() {
    let mut t = FloorTable::new();
    t.insert(1, &[sym(0, 1, 10, None)], 10).unwrap();
    assert_eq!(t.symbol_of(1, 0), Some(NodeId(0)));
    assert_eq!(t.floor_at(0x100, 0.5), None);
}
