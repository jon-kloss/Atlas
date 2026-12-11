use std::collections::HashMap;

use atlas_core::NodeId;
use atlas_layout::{
    Bucket, ContainerIn, ContainerKind, FileIn, Layout, Measure, Rect, Role, SurveyRules, survey,
    survey_with,
};

/// "No commit time" (no git): falls through to path order.
const NO_COMMIT: i64 = i64::MAX;

/// FNV-1a 64 of a kind tag and a path: stable node ids for the fixtures.
fn id_of(tag: u8, path: &[u8]) -> NodeId {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in std::iter::once(&tag).chain(path) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    NodeId(h)
}

fn container(kind: ContainerKind, path: &[u8]) -> ContainerIn {
    ContainerIn {
        id: id_of(kind as u8 + 1, path),
        kind,
        role: Role::Library,
        pinned_order: None,
        first_commit: NO_COMMIT,
        path: path.to_vec(),
        children: Vec::new(),
        files: Vec::new(),
    }
}

/// Builds City > District (top-level folder) > Module (directory) > files.
/// A container's first commit is the minimum over its files.
fn tree_from(files: Vec<FileIn>) -> ContainerIn {
    let mut districts: Vec<ContainerIn> = Vec::new();
    let mut d_index: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut m_index: HashMap<Vec<u8>, (usize, usize)> = HashMap::new();
    for f in files {
        let dir = match f.path.iter().rposition(|&b| b == b'/') {
            Some(i) => f.path[..i].to_vec(),
            None => Vec::new(),
        };
        let top = dir.split(|&b| b == b'/').next().unwrap_or(&[]).to_vec();
        let di = *d_index.entry(top.clone()).or_insert_with(|| {
            districts.push(container(ContainerKind::District, &top));
            districts.len() - 1
        });
        let (di, mi) = *m_index.entry(dir.clone()).or_insert_with(|| {
            districts[di]
                .children
                .push(container(ContainerKind::Module, &dir));
            (di, districts[di].children.len() - 1)
        });
        let d = &mut districts[di];
        d.first_commit = d.first_commit.min(f.first_commit);
        let m = &mut d.children[mi];
        m.first_commit = m.first_commit.min(f.first_commit);
        m.files.push(f);
    }
    let mut city = container(ContainerKind::City, b"");
    city.first_commit = districts
        .iter()
        .map(|d| d.first_commit)
        .min()
        .unwrap_or(NO_COMMIT);
    city.children = districts;
    city
}

fn file(path: &[u8], measure: Measure, first_commit: i64) -> FileIn {
    FileIn {
        id: id_of(0, path),
        measure,
        first_commit,
        path: path.to_vec(),
    }
}

fn fixture_files() -> Vec<FileIn> {
    include_str!("fixtures/survey-tree.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let mut it = l.split_whitespace();
            let path = it.next().unwrap().as_bytes();
            let m = it.next().unwrap();
            let measure = match m.strip_suffix('b') {
                Some(bytes) => Measure::AssetBytes(bytes.parse().unwrap()),
                None => Measure::Lines(m.parse().unwrap()),
            };
            let t = it.next().unwrap();
            let first_commit = if t == "-" {
                NO_COMMIT
            } else {
                t.parse().unwrap()
            };
            file(path, measure, first_commit)
        })
        .collect()
}

fn fixture() -> ContainerIn {
    tree_from(fixture_files())
}

/// SplitMix64, for generated trees and shuffles.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A repository-shaped tree of `n` files: districts of up to 200 modules of
/// up to 40 files, commit times with many ties, some files without one.
fn generated(n: u32, seed: u64) -> ContainerIn {
    let mut rng = Rng(seed);
    let mut files = Vec::with_capacity(n as usize);
    let (mut d, mut m, mut in_m, mut m_left, mut d_left) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for i in 0..n {
        if m_left == 0 {
            if d_left == 0 {
                d += 1;
                d_left = 1 + rng.below(200) as u32;
            }
            d_left -= 1;
            m += 1;
            in_m = 0;
            m_left = 1 + rng.below(40) as u32;
        }
        m_left -= 1;
        in_m += 1;
        let path = format!("d{d}/m{m}/f{in_m}_{i}.rs");
        let lines = [10, 30, 70, 150, 300, 600, 1200, 3000][rng.below(8) as usize];
        let t = match rng.below(4) {
            0 => NO_COMMIT,
            k => 1_500_000_000 + i64::from(k as u8) * 1000,
        };
        files.push(file(path.as_bytes(), Measure::Lines(lines), t));
    }
    tree_from(files)
}

/// Same tree with every child list in a different order.
fn shuffled(c: &ContainerIn, rng: &mut Rng) -> ContainerIn {
    let mut c = c.clone();
    for i in (1..c.children.len()).rev() {
        c.children.swap(i, rng.below(i as u64 + 1) as usize);
    }
    for i in (1..c.files.len()).rev() {
        c.files.swap(i, rng.below(i as u64 + 1) as usize);
    }
    c.children = c.children.iter().map(|ch| shuffled(ch, rng)).collect();
    c
}

/// Every field of the layout as bytes, in order.
fn layout_bytes(l: &Layout) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend(l.extent.0.to_le_bytes());
    v.extend(l.extent.1.to_le_bytes());
    for c in &l.containers {
        v.extend(c.node.0.to_le_bytes());
        v.push(c.kind as u8);
        v.extend(c.parent.map_or(u64::MAX, |p| p.0).to_le_bytes());
        for x in [c.rect.col, c.rect.row, c.rect.w, c.rect.h] {
            v.extend(x.to_le_bytes());
        }
    }
    for p in &l.plots {
        v.extend(p.node.0.to_le_bytes());
        v.extend(p.parent.0.to_le_bytes());
        v.extend(p.col.to_le_bytes());
        v.extend(p.row.to_le_bytes());
        v.push(p.bucket.0);
    }
    v
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn count_files(c: &ContainerIn) -> usize {
    c.files.len() + c.children.iter().map(count_files).sum::<usize>()
}

fn count_containers(c: &ContainerIn) -> usize {
    1 + c.children.iter().map(count_containers).sum::<usize>()
}

/// No overlaps, containment and slack. For every container, its direct
/// children (containers and plots) lie inside its contents (the whole rect
/// for the root, which has no border) and do not overlap each other; the
/// contents are at least `num / den` times the children's area.
fn check_invariants(tree: &ContainerIn, l: &Layout, rules: &SurveyRules) {
    assert_eq!(l.plots.len(), count_files(tree));
    assert_eq!(l.containers.len(), count_containers(tree));
    let root = l.container(tree.id).expect("root container");
    assert_eq!(root.parent, None);
    assert_eq!(
        root.rect,
        Rect {
            col: 0,
            row: 0,
            w: l.extent.0,
            h: l.extent.1
        }
    );

    let mut kids: HashMap<NodeId, Vec<Rect>> = HashMap::new();
    for c in &l.containers {
        if let Some(p) = c.parent {
            kids.entry(p).or_default().push(c.rect);
        }
    }
    for p in &l.plots {
        let side = p.bucket.side();
        kids.entry(p.parent).or_default().push(Rect {
            col: p.col,
            row: p.row,
            w: side,
            h: side,
        });
    }
    for (parent, rects) in &kids {
        let pc = l.container(*parent).expect("parent exists");
        let inner = if pc.parent.is_none() {
            pc.rect
        } else {
            pc.rect.inner()
        };
        let (w, h) = (inner.w as usize, inner.h as usize);
        let mut map = vec![false; w * h];
        let mut area = 0u64;
        for r in rects {
            assert!(inner.contains(*r), "{r:?} outside {inner:?}");
            area += r.area();
            for row in (r.row - inner.row) as usize..(r.row - inner.row + r.h) as usize {
                for col in (r.col - inner.col) as usize..(r.col - inner.col + r.w) as usize {
                    let cell = &mut map[row * w + col];
                    assert!(!*cell, "overlap in {parent:?} at {col},{row}");
                    *cell = true;
                }
            }
        }
        assert!(
            inner.area() * rules.slack_den >= area * rules.slack_num,
            "{area} children in {} cells",
            inner.area()
        );
    }
}

#[test]
fn fixture_invariants_and_pinned_hash() {
    let tree = fixture();
    let l = survey(&tree);
    check_invariants(&tree, &l, &SurveyRules::default());
    // CI runs this on Linux, macOS and Windows: one constant for all three.
    assert_eq!(
        fnv(&layout_bytes(&l)),
        PINNED_FIXTURE_HASH,
        "extent {:?}",
        l.extent
    );
}
const PINNED_FIXTURE_HASH: u64 = 4_879_923_208_943_795_384;

#[test]
fn same_tree_and_shuffled_tree_give_identical_bytes() {
    let mut rng = Rng(88);
    for tree in [fixture(), generated(20_000, 1)] {
        let a = layout_bytes(&survey(&tree));
        assert_eq!(a, layout_bytes(&survey(&tree)));
        for _ in 0..3 {
            assert_eq!(a, layout_bytes(&survey(&shuffled(&tree, &mut rng))));
        }
    }
}

#[test]
fn generated_100k_invariants() {
    let tree = generated(100_000, 7);
    check_invariants(&tree, &survey(&tree), &SurveyRules::default());
}

#[test]
#[ignore = "slow in debug; run with --release -- --ignored"]
fn generated_1m_invariants() {
    let tree = generated(1_000_000, 7);
    check_invariants(&tree, &survey(&tree), &SurveyRules::default());
}

#[test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
fn surveys_1m_in_under_ten_seconds() {
    let tree = generated(1_000_000, 7);
    let start = std::time::Instant::now();
    let l = survey(&tree);
    let took = start.elapsed();
    eprintln!(
        "1,000,000 files: survey {took:?}, {} containers, extent {:?}",
        l.containers.len(),
        l.extent
    );
    assert_eq!(l.plots.len(), 1_000_000);
    assert!(took.as_secs() < 10, "took {took:?}");
}

#[test]
fn other_rules_still_hold_their_slack() {
    let tree = fixture();
    let rules = SurveyRules {
        slack_num: 150,
        slack_den: 100,
    };
    let l = survey_with(&tree, &rules);
    check_invariants(&tree, &l, &rules);
    assert_ne!(layout_bytes(&l), layout_bytes(&survey(&tree)));
}

#[test]
fn empty_repository_is_a_single_empty_plot() {
    let tree = container(ContainerKind::City, b"");
    let l = survey(&tree);
    assert_eq!(l.extent, (1, 1));
    assert!(l.plots.is_empty());
    assert_eq!(l.containers.len(), 1);
}

#[test]
fn one_file_repository() {
    let tree = tree_from(vec![file(b"main.rs", Measure::Lines(120), NO_COMMIT)]);
    let l = survey(&tree);
    check_invariants(&tree, &l, &SurveyRules::default());
    assert_eq!(l.plots.len(), 1);
    assert_eq!(l.plots[0].bucket, Bucket(3));
    // 4x4 plot: module contents 5 wide (ceil(sqrt(17.92))), 4 high, so 7x6
    // with the border. District: 48 cells -> 7 wide, 7 high, 9x9 with the
    // border. City: 91 cells -> 10 north-south, 10 east.
    assert_eq!(
        l.container(tree.children[0].children[0].id).unwrap().rect.w,
        7
    );
    assert_eq!(l.container(tree.children[0].id).unwrap().rect.h, 9);
    assert_eq!(l.extent, (10, 10));
}

/// Top-left cells of the plots of `module`, in the order of `paths`.
fn cells(l: &Layout, paths: &[&[u8]]) -> Vec<(u32, u32)> {
    paths
        .iter()
        .map(|p| {
            let r = l.plot(id_of(0, p)).unwrap();
            (r.row, r.col)
        })
        .collect()
}

#[test]
fn no_git_orders_by_path() {
    // Equal sizes, so step 3 places them in reading order. Supplied
    // backwards; no commit times.
    let paths: Vec<Vec<u8>> = (0..12)
        .map(|i| format!("a/f{i:02}.rs").into_bytes())
        .collect();
    let files = paths
        .iter()
        .rev()
        .map(|p| file(p, Measure::Lines(10), NO_COMMIT))
        .collect();
    let l = survey(&tree_from(files));
    let refs: Vec<&[u8]> = paths.iter().map(Vec::as_slice).collect();
    let got = cells(&l, &refs);
    let mut sorted = got.clone();
    sorted.sort();
    assert_eq!(got, sorted, "plots not in path order");
}

#[test]
fn first_commit_comes_before_path() {
    // b is older than a, so b goes first; ties fall back to path.
    let files = vec![
        file(b"m/a.rs", Measure::Lines(10), 200),
        file(b"m/b.rs", Measure::Lines(10), 100),
        file(b"m/c.rs", Measure::Lines(10), 200),
        file(b"m/d.rs", Measure::Lines(10), NO_COMMIT),
    ];
    let l = survey(&tree_from(files));
    let got = cells(&l, &[b"m/b.rs", b"m/a.rs", b"m/c.rs", b"m/d.rs"]);
    let mut sorted = got.clone();
    sorted.sort();
    assert_eq!(got, sorted);
}

/// A district holding one module of `n` small files.
fn district(name: &str, role: Role, pinned: Option<u32>, first_commit: i64) -> ContainerIn {
    let mut d = container(ContainerKind::District, name.as_bytes());
    d.role = role;
    d.pinned_order = pinned;
    d.first_commit = first_commit;
    let mut m = container(ContainerKind::Module, name.as_bytes());
    m.files = (0..4)
        .map(|i| {
            file(
                format!("{name}/f{i}").as_bytes(),
                Measure::Lines(10),
                NO_COMMIT,
            )
        })
        .collect();
    d.children.push(m);
    d
}

/// (column, row) of each district: the city's packing direction is west
/// first, then north, so step 1 order is increasing (column, row) when the
/// districts are all the same size.
fn district_cols(l: &Layout, names: &[&str]) -> Vec<(u32, u32)> {
    names
        .iter()
        .map(|n| {
            let r = l
                .container(id_of(ContainerKind::District as u8 + 1, n.as_bytes()))
                .unwrap()
                .rect;
            (r.col, r.row)
        })
        .collect()
}

#[test]
fn districts_read_west_to_east_in_role_order() {
    let mut city = container(ContainerKind::City, b"");
    // Supplied out of order; the oldest district has the last role.
    city.children = vec![
        district("lib", Role::Library, None, 5),
        district("infra", Role::InfraOrTooling, None, 1),
        district("app", Role::ClientOrApp, None, 9),
        district("data", Role::Data, None, 3),
        district("svc", Role::Service, None, 7),
    ];
    let l = survey(&city);
    check_invariants(&city, &l, &SurveyRules::default());
    let cols = district_cols(&l, &["app", "svc", "lib", "data", "infra"]);
    assert!(cols.windows(2).all(|w| w[0] < w[1]), "{cols:?}");
}

#[test]
fn pinned_districts_come_first_in_pin_order() {
    let mut city = container(ContainerKind::City, b"");
    city.children = vec![
        district("a", Role::ClientOrApp, None, 1),
        district("b", Role::Library, Some(2), 9),
        district("c", Role::Data, Some(1), 9),
        district("d", Role::ClientOrApp, None, 2),
    ];
    let l = survey(&city);
    let cols = district_cols(&l, &["c", "b", "a", "d"]);
    assert!(cols.windows(2).all(|w| w[0] < w[1]), "{cols:?}");
}

#[test]
fn regions_pack_their_districts_with_a_border() {
    let mut city = container(ContainerKind::City, b"");
    for r in ["north", "south"] {
        let mut region = container(ContainerKind::Region, r.as_bytes());
        for d in 0..3 {
            let name = format!("{r}/d{d}");
            let mut dist = district(&name, Role::Library, None, NO_COMMIT);
            dist.id = id_of(ContainerKind::District as u8 + 1, name.as_bytes());
            region.children.push(dist);
        }
        city.children.push(region);
    }
    let l = survey(&city);
    check_invariants(&city, &l, &SurveyRules::default());
    let regions: Vec<_> = l
        .containers
        .iter()
        .filter(|c| c.kind == ContainerKind::Region)
        .collect();
    assert_eq!(regions.len(), 2);
    assert!(regions.iter().all(|r| r.parent == Some(city.id)));
    let districts = l
        .containers
        .iter()
        .filter(|c| c.kind == ContainerKind::District);
    for d in districts {
        let p = l.container(d.parent.unwrap()).unwrap();
        assert_eq!(p.kind, ContainerKind::Region);
    }
}

#[test]
fn layout_converts_to_a_city() {
    let tree = fixture();
    let l = survey(&tree);
    let city = atlas_layout::City::from(&l);
    assert_eq!(city.buildings.len(), l.plots.len());
    assert!(
        city.buildings
            .iter()
            .all(|b| b.module != atlas_layout::NONE)
    );
}
