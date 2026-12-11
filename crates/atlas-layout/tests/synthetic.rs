use atlas_layout::{Bucket, Rect, SyntheticCity, SyntheticParams, generate};

fn params(buildings: u32) -> SyntheticParams {
    SyntheticParams {
        buildings,
        ..SyntheticParams::default()
    }
}

/// FNV-1a over (col, row, bucket, module) of every building, in order.
fn plot_hash(city: &SyntheticCity) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for b in &city.buildings {
        eat(&b.col.to_le_bytes());
        eat(&b.row.to_le_bytes());
        eat(&[b.bucket]);
        eat(&b.module.to_le_bytes());
    }
    h
}

/// Mark `r` in a bitmap of the city; false if any cell was already marked.
fn mark(map: &mut [bool], width: usize, r: Rect) -> bool {
    for row in r.row as usize..(r.row + r.h) as usize {
        for col in r.col as usize..(r.col + r.w) as usize {
            let cell = &mut map[row * width + col];
            if *cell {
                return false;
            }
            *cell = true;
        }
    }
    true
}

fn check_invariants(city: &SyntheticCity, expected: u32) {
    assert_eq!(city.buildings.len(), expected as usize);
    let (w, h) = (city.extent.0 as usize, city.extent.1 as usize);
    let whole = Rect {
        col: 0,
        row: 0,
        w: city.extent.0,
        h: city.extent.1,
    };

    // Districts: inside the city, no overlap.
    let mut map = vec![false; w * h];
    for d in &city.districts {
        assert!(whole.contains(d.rect), "district outside the city");
        assert!(mark(&mut map, w, d.rect), "districts overlap");
    }
    // Modules: inside the district's contents, no overlap.
    let mut map = vec![false; w * h];
    let mut seen_modules = 0;
    for (di, d) in city.districts.iter().enumerate() {
        let mut child_area = 0u64;
        for m in &city.modules[d.first_child as usize..(d.first_child + d.child_count) as usize] {
            assert_eq!(m.parent as usize, di);
            assert!(
                d.rect.inner().contains(m.rect),
                "module outside its district's border"
            );
            assert!(mark(&mut map, w, m.rect), "modules overlap");
            child_area += m.rect.area();
            seen_modules += 1;
        }
        assert_slack(d.rect.inner().area(), child_area);
    }
    assert_eq!(seen_modules, city.modules.len());
    // Buildings: inside the module's contents, no overlap.
    let mut map = vec![false; w * h];
    let mut seen = 0usize;
    for (mi, m) in city.modules.iter().enumerate() {
        let mut child_area = 0u64;
        for b in &city.buildings[m.first_child as usize..(m.first_child + m.child_count) as usize] {
            assert_eq!(b.module as usize, mi);
            let side = Bucket(b.bucket).side();
            let plot = Rect {
                col: b.col,
                row: b.row,
                w: side,
                h: side,
            };
            assert!(
                m.rect.inner().contains(plot),
                "plot outside its module's border"
            );
            assert!(mark(&mut map, w, plot), "plots overlap");
            assert!((1.0..=40.0).contains(&b.height), "height {}", b.height);
            child_area += plot.area();
            seen += 1;
        }
        assert_slack(m.rect.inner().area(), child_area);
    }
    assert_eq!(seen, city.buildings.len());
}

/// SDD 4.3 step 2 sizes a container at 1.12 times its children, which leaves
/// at least 1 - 1/1.12 = 10.7% free (the SDD prose says 12%; see the PR).
fn assert_slack(content_area: u64, child_area: u64) {
    assert!(
        content_area * 100 >= child_area * 112,
        "{child_area} children in {content_area} cells"
    );
}

#[test]
fn invariants_hold_at_100k() {
    let city = generate(&params(100_000));
    check_invariants(&city, 100_000);
}

#[test]
#[ignore = "slow in debug; run with --release -- --ignored"]
fn invariants_hold_at_1m() {
    let city = generate(&params(1_000_000));
    check_invariants(&city, 1_000_000);
}

#[test]
fn same_seed_same_plots() {
    let a = generate(&params(20_000));
    let b = generate(&params(20_000));
    assert_eq!(plot_hash(&a), plot_hash(&b));
    assert_eq!(a.extent, b.extent);
    let c = generate(&SyntheticParams {
        seed: 7,
        ..params(20_000)
    });
    assert_ne!(plot_hash(&a), plot_hash(&c));
}

#[test]
fn plot_hash_is_pinned() {
    // CI runs this on Linux, macOS and Windows: one constant for all three.
    let city = generate(&params(100_000));
    assert_eq!(
        plot_hash(&city),
        PINNED_HASH_100K,
        "extent {:?}",
        city.extent
    );
}
const PINNED_HASH_100K: u64 = 11_693_125_725_208_723_463;

#[test]
fn degenerate_sizes() {
    let empty = generate(&params(0));
    assert!(empty.buildings.is_empty() && empty.districts.is_empty());
    assert_eq!(empty.extent, (0, 0));

    let one = generate(&params(1));
    check_invariants(&one, 1);
    assert_eq!(one.districts.len(), 1);
    assert_eq!(one.modules.len(), 1);

    let mut p = params(500);
    p.files_per_module.max = 1;
    let city = generate(&p);
    check_invariants(&city, 500);
    assert!(city.modules.iter().all(|m| m.child_count == 1));

    let mut p = params(500);
    p.files_per_module.max = 0;
    p.modules_per_district.max = 0;
    check_invariants(&generate(&p), 500);
}

#[test]
fn bad_weights_do_not_panic() {
    let mut p = params(300);
    p.bucket_weights = [0.0; 8];
    let city = generate(&p);
    check_invariants(&city, 300);
    assert!(city.buildings.iter().all(|b| b.bucket == 0));
    p.bucket_weights = [f32::INFINITY, f32::MAX, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    check_invariants(&generate(&p), 300);
    p.bucket_weights = [f32::NAN, -1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 5.0];
    let city = generate(&p);
    assert!(city.buildings.iter().all(|b| b.bucket == 7));
}

#[test]
fn describe_lists_every_parameter() {
    let d = SyntheticParams::default().describe();
    let names: Vec<&str> = d.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        names,
        [
            "seed",
            "buildings",
            "bucket_weights",
            "files_per_module",
            "modules_per_district",
            "reach_tail"
        ]
    );
}

#[test]
fn bucket_mix_follows_the_weights() {
    let city = generate(&params(100_000));
    let mut counts = [0u32; 8];
    for b in &city.buildings {
        counts[b.bucket as usize] += 1;
    }
    let weights = SyntheticParams::default().bucket_weights;
    let total: f32 = weights.iter().sum();
    for (i, &c) in counts.iter().enumerate() {
        let want = weights[i] / total;
        let got = c as f32 / 100_000.0;
        assert!((want - got).abs() < 0.01, "bucket {i}: {got} vs {want}");
    }
}

#[test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
fn generates_1m_in_under_ten_seconds() {
    let start = std::time::Instant::now();
    let city = generate(&params(1_000_000));
    let took = start.elapsed();
    eprintln!(
        "1,000,000 buildings: {took:?}, {} districts, {} modules, extent {:?}, hash {:#x}",
        city.districts.len(),
        city.modules.len(),
        city.extent,
        plot_hash(&city)
    );
    assert_eq!(city.buildings.len(), 1_000_000);
    assert!(took.as_secs() < 10, "took {took:?}");
}
