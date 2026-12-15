//! Ribbon set (SDD 6.3, 19): merging into highways, the 150 cap, routing
//! along the containment tree, hubs and Possible edges left out, patching,
//! determinism, and the cost at 100,000 and 1,000,000 synthetic files.

use std::time::Instant;

use atlas_core::{Confidence, EdgeKind};
use atlas_layout::{Building, City, Container, NONE, Rect, SyntheticParams, generate};
use atlas_scene::ribbons::{
    ConfidenceClass, ContainerLevel, ContainerRef, Direction, Grain, MAX_RIBBONS, RIBBON_BYTES,
    RibbonEdge, RibbonError, RibbonSet, RibbonTable, ViewParams, crosses_sibling_plate, exit,
};

fn rect(col: u32, row: u32, w: u32, h: u32) -> Rect {
    Rect { col, row, w, h }
}

fn container(r: Rect, parent: u32, first_child: u32, child_count: u32) -> Container {
    Container {
        rect: r,
        parent,
        first_child,
        child_count,
    }
}

/// Three levels: two regions, three districts, five modules, two
/// buildings per module (module m holds buildings 2m and 2m + 1).
///
/// ```text
///  R0 (0,0 50x60)            R1 (50,0 50x60)
///   D0 (1,1 48x28): M0, M1    D2 (51,1 48x58): M3, M4
///   D1 (1,31 48x28): M2
/// ```
fn fixture() -> City {
    let regions = vec![
        container(rect(0, 0, 50, 60), NONE, 0, 2),
        container(rect(50, 0, 50, 60), NONE, 2, 1),
    ];
    let districts = vec![
        container(rect(1, 1, 48, 28), 0, 0, 2),
        container(rect(1, 31, 48, 28), 0, 2, 1),
        container(rect(51, 1, 48, 58), 1, 3, 2),
    ];
    let mods = [
        (rect(2, 2, 22, 26), 0),
        (rect(25, 2, 22, 26), 0),
        (rect(2, 32, 46, 26), 1),
        (rect(52, 2, 46, 26), 2),
        (rect(52, 30, 46, 28), 2),
    ];
    let modules: Vec<Container> = mods
        .iter()
        .enumerate()
        .map(|(i, &(r, p))| container(r, p, 2 * i as u32, 2))
        .collect();
    let mut buildings = Vec::new();
    for (i, &(r, _)) in mods.iter().enumerate() {
        for (dx, bucket) in [(1, 2u8), (5, 0u8)] {
            buildings.push(Building {
                col: r.col + dx,
                row: r.row + 1,
                bucket,
                module: i as u32,
                height: 1.0,
            });
        }
    }
    City {
        extent: (100, 60),
        regions,
        districts,
        modules,
        buildings,
        ..City::default()
    }
}

fn edge(src: u32, dst: u32, kind: EdgeKind, confidence: Confidence, count: u32) -> RibbonEdge {
    RibbonEdge {
        src,
        dst,
        kind,
        confidence,
        count,
    }
}

fn district(i: u32) -> ContainerRef {
    ContainerRef::new(ContainerLevel::District, i)
}

fn module(i: u32) -> ContainerRef {
    ContainerRef::new(ContainerLevel::Module, i)
}

fn view(t: &RibbonTable, city: &City, grain: Grain) -> RibbonSet {
    t.view(
        city,
        &ViewParams {
            grain,
            ..ViewParams::default()
        },
    )
}

/// Every count of the table is in a ribbon or accounted for.
fn assert_conserved(t: &RibbonTable, set: &RibbonSet) {
    let s = set.stats;
    assert_eq!(s.dropped, s.dropped_met + s.dropped_top);
    assert_eq!(s.dropped_pairs, s.dropped_met_pairs + s.dropped_top_pairs);
    let drawn: u64 = set.ribbons.iter().map(|r| u64::from(r.count)).sum();
    assert_eq!(
        drawn + s.dropped + s.inside + s.left_out_possible + s.left_out_hubs + s.unplaced,
        t.stats().between,
        "{s:?}"
    );
}

#[test]
fn edges_between_two_districts_merge_into_one_highway() {
    let city = fixture();
    use Confidence::*;
    use EdgeKind::*;
    let edges = [
        edge(0, 6, Imports, Resolved, 3),  // M0 -> M3
        edge(1, 7, Calls, Likely, 4),      // M0 -> M3
        edge(6, 0, Imports, Exact, 2),     // M3 -> M0
        edge(2, 8, UsesType, Resolved, 1), // M1 -> M4
        edge(0, 6, Imports, Possible, 100),
        edge(0, 1, Imports, Resolved, 50), // inside M0
        edge(0, 2, Imports, Resolved, 7),  // M0 -> M1, inside D0
    ];
    let t = RibbonTable::build(&city, edges, &[]);
    assert_eq!(t.stats().inside, 50);
    assert_eq!(t.stats().between, 117);

    let set = view(&t, &city, Grain::District);
    assert_eq!(set.ribbons.len(), 1);
    let r = set.ribbons[0];
    assert_eq!((r.from, r.to), (district(0), district(2)));
    assert_eq!(r.count, 10);
    assert_eq!(r.kind, Imports, "imports 5 beat calls 4 and uses-type 1");
    assert_eq!(r.class, ConfidenceClass::Solid, "likely is 4 of 10");
    assert_eq!(r.direction, Direction::Both);
    assert_eq!(r.width, atlas_scene::ribbons::width_for(10));
    assert_eq!(set.stats.left_out_possible, 100);
    assert_eq!(set.stats.inside, 7);
    assert_conserved(&t, &set);

    // With Possible edges on, the highway is mostly Possible: dashed.
    let all = t.view(
        &city,
        &ViewParams {
            include_possible: true,
            ..ViewParams::default()
        },
    );
    assert_eq!(all.ribbons[0].count, 110);
    assert_eq!(all.ribbons[0].class, ConfidenceClass::Dashed);
    assert_conserved(&t, &all);

    // At module grain, M0-M3, M0-M1 and M1-M4 are three highways.
    let m = view(&t, &city, Grain::Module);
    let pairs: Vec<_> = m.ribbons.iter().map(|r| (r.from, r.to, r.count)).collect();
    assert_eq!(
        pairs,
        vec![
            (module(0), module(3), 9),
            (module(0), module(1), 7),
            (module(1), module(4), 1),
        ]
    );
    assert_eq!(m.ribbons[1].direction, Direction::Forward);
    assert_conserved(&t, &m);
}

#[test]
fn class_and_direction_rules() {
    let city = fixture();
    use Confidence::*;
    let t = RibbonTable::build(
        &city,
        [
            edge(6, 0, EdgeKind::Calls, Likely, 3),
            edge(7, 0, EdgeKind::Imports, Resolved, 2),
        ],
        &[],
    );
    let r = view(&t, &city, Grain::District).ribbons[0];
    assert_eq!(r.class, ConfidenceClass::Thin, "likely 3 of 5");
    assert_eq!(r.direction, Direction::Backward, "from D2 to D0");
    assert_eq!(r.kind, EdgeKind::Calls);

    // A tie between kinds goes to the lower kind.
    let t = RibbonTable::build(
        &city,
        [
            edge(0, 6, EdgeKind::Calls, Resolved, 2),
            edge(0, 6, EdgeKind::Imports, Resolved, 2),
        ],
        &[],
    );
    assert_eq!(
        view(&t, &city, Grain::District).ribbons[0].kind,
        EdgeKind::Imports
    );
}

#[test]
fn hubs_are_left_out_when_told() {
    let city = fixture();
    let edges = [
        edge(0, 6, EdgeKind::Imports, Confidence::Resolved, 3),
        edge(1, 7, EdgeKind::Imports, Confidence::Resolved, 4),
        edge(7, 4, EdgeKind::Imports, Confidence::Resolved, 5), // M3 -> M2
    ];
    let t = RibbonTable::build(&city, edges, &[7]);
    assert_eq!(t.hubs(), &[7]);
    let with = view(&t, &city, Grain::District);
    assert_eq!(with.ribbons.len(), 2);
    let without = t.view(
        &city,
        &ViewParams {
            leave_out_hubs: true,
            ..ViewParams::default()
        },
    );
    assert_eq!(without.ribbons.len(), 1);
    assert_eq!(without.ribbons[0].count, 3);
    assert_eq!(without.stats.left_out_hubs, 9);
    assert_conserved(&t, &without);
}

#[test]
fn routing_follows_the_containment_tree() {
    let city = fixture();
    let t = RibbonTable::build(
        &city,
        [
            edge(0, 6, EdgeKind::Imports, Confidence::Resolved, 3), // M0 -> M3
            edge(0, 2, EdgeKind::Imports, Confidence::Resolved, 1), // M0 -> M1
        ],
        &[],
    );
    let set = view(&t, &city, Grain::Module);
    let far = set.ribbons.iter().find(|r| r.to == module(3)).unwrap();
    assert_eq!(far.ends, [[13.0, 15.0], [75.0, 15.0]]);
    // Up: M0 east edge, D0 south edge, R0 east edge; down: R1 west edge,
    // D2 (centred in R1) south edge, M3 south edge.
    assert_eq!(
        far.control_points(),
        &[
            [24.0, 15.0],
            [25.0, 29.0],
            [50.0, 30.0],
            [50.0, 30.0],
            [75.0, 59.0],
            [75.0, 28.0],
        ]
    );
    // Siblings: only their own exits.
    let near = set.ribbons.iter().find(|r| r.to == module(1)).unwrap();
    assert_eq!(near.control_points(), &[[24.0, 15.0], [25.0, 15.0]]);
    // Every ribbon that leaves M0 leaves through the same exit.
    assert_eq!(far.controls[0], near.controls[0]);
    assert_eq!(exit(&city, module(0)), [24.0, 15.0]);

    // District grain: D0 and D2 are in different regions.
    let d = view(&t, &city, Grain::District);
    assert_eq!(
        d.ribbons[0].control_points(),
        &[[25.0, 29.0], [50.0, 30.0], [50.0, 30.0], [75.0, 59.0]]
    );
}

/// A control point is on the boundary of a container and never inside or
/// on a plot.
fn assert_on_streets(city: &City, set: &RibbonSet) {
    for r in &set.ribbons {
        for p in r.control_points() {
            for b in &city.buildings {
                let side = f32::from(b.bucket) + 1.0;
                let (x0, y0) = (b.col as f32, b.row as f32);
                let inside = p[0] >= x0 && p[0] <= x0 + side && p[1] >= y0 && p[1] <= y0 + side;
                assert!(!inside, "control {p:?} of {r:?} touches plot {b:?}");
            }
            let on_edge = |c: &Container| {
                let (x0, y0) = (c.rect.col as f32, c.rect.row as f32);
                let (x1, y1) = (x0 + c.rect.w as f32, y0 + c.rect.h as f32);
                let within = p[0] >= x0 && p[0] <= x1 && p[1] >= y0 && p[1] <= y1;
                within && (p[0] == x0 || p[0] == x1 || p[1] == y0 || p[1] == y1)
            };
            assert!(
                city.modules
                    .iter()
                    .chain(&city.districts)
                    .chain(&city.regions)
                    .any(on_edge),
                "control {p:?} is on no plate edge"
            );
        }
    }
}

#[test]
fn control_points_are_on_streets() {
    let city = fixture();
    let edges: Vec<_> = (0..10)
        .flat_map(|a| (0..10).map(move |b| (a, b)))
        .map(|(a, b)| edge(a, b, EdgeKind::Imports, Confidence::Resolved, 1 + a + b))
        .collect();
    let t = RibbonTable::build(&city, edges, &[]);
    for g in [Grain::District, Grain::Module] {
        assert_on_streets(&city, &view(&t, &city, g));
    }
    let (gc, ge) = generated(20_000, 3);
    let t = RibbonTable::build(&gc, ge, &[]);
    for g in [Grain::District, Grain::Module] {
        let set = view(&t, &gc, g);
        assert!(!set.ribbons.is_empty());
        assert_on_streets(&gc, &set);
    }
}

/// A generated city with about 8 modules per district, so it has many
/// districts.
fn city_with_districts(n: u32, seed: u64) -> City {
    generate(&SyntheticParams {
        buildings: n,
        seed,
        modules_per_district: atlas_layout::synthetic::CountDist {
            median: 8,
            sigma: 0.5,
            max: 40,
        },
        ..SyntheticParams::default()
    })
}

/// How many ribbons of a set have a straight 2D segment over a sibling
/// plate, and the share.
fn crossing(city: &City, set: &RibbonSet) -> (usize, f64) {
    let n = set
        .ribbons
        .iter()
        .filter(|r| crosses_sibling_plate(city, r))
        .count();
    (n, n as f64 / set.ribbons.len().max(1) as f64)
}

#[test]
fn sibling_plate_crossings_are_measured() {
    let city = fixture();
    // M0 -> M1: centre, shared exits on the common edge, centre. Clear.
    let t = RibbonTable::build(
        &city,
        [
            edge(0, 2, EdgeKind::Imports, Confidence::Resolved, 1),
            // M2 (D1) -> M1 (D0): M2's and D1's exits, D0's, M1's, all on
            // one street line x = 25 that runs along M1's west edge. Clear.
            edge(4, 2, EdgeKind::Imports, Confidence::Resolved, 1),
        ],
        &[],
    );
    let set = view(&t, &city, Grain::Module);
    let near = set.ribbons.iter().find(|r| r.from == module(0)).unwrap();
    assert!(!crosses_sibling_plate(&city, near));
    let far = set.ribbons.iter().find(|r| r.from == module(1)).unwrap();
    assert_eq!(far.to, module(2));
    assert!(!crosses_sibling_plate(&city, far), "{far:?}");
    // M0 -> M3 at module grain goes from R0's exit to D2's south exit
    // (75, 59), straight across M4's plate.
    let t = RibbonTable::build(
        &city,
        [edge(0, 6, EdgeKind::Imports, Confidence::Resolved, 1)],
        &[],
    );
    let r = view(&t, &city, Grain::Module).ribbons[0];
    assert!(crosses_sibling_plate(&city, &r));
    let (g, edges) = generated(20_000, 31);
    let gt = RibbonTable::build(&g, edges, &[]);
    for grain in [Grain::District, Grain::Module] {
        let s = view(&gt, &g, grain);
        let (n, share) = crossing(&g, &s);
        println!(
            "generated 20,000: {grain:?}: {n} of {} cross a sibling plate ({:.0}%)",
            s.ribbons.len(),
            share * 100.0
        );
        assert!(n <= s.ribbons.len());
    }
    let gc = grid_city();
    let gt = RibbonTable::build(
        &gc,
        (0..gc.buildings.len() as u32).map(|b| {
            edge(
                b,
                (b * 37 + 11) % gc.buildings.len() as u32,
                EdgeKind::Calls,
                Confidence::Exact,
                1,
            )
        }),
        &[],
    );
    for grain in [Grain::District, Grain::Module] {
        let s = view(&gt, &gc, grain);
        let (n, share) = crossing(&gc, &s);
        println!(
            "grid city: {grain:?}: {n} of {} cross a sibling plate ({:.0}%)",
            s.ribbons.len(),
            share * 100.0
        );
    }
}

/// A generated city and seeded edges between its buildings.
fn generated(n: u32, seed: u64) -> (atlas_layout::SyntheticCity, Vec<RibbonEdge>) {
    let c = city_with_districts(n, seed);
    let mut s = seed;
    let mut next = move || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        s >> 33
    };
    let len = c.buildings.len() as u64;
    let edges = (0..n as u64 * 3)
        .map(|_| {
            let src = (next() % len) as u32;
            // Half the edges stay near the source, the rest go anywhere.
            let dst = if next() % 2 == 0 {
                ((u64::from(src) + next() % 64) % len) as u32
            } else {
                (next() % len) as u32
            };
            let kind = EdgeKind::from_value((next() % 13) as u8).unwrap();
            let confidence = Confidence::from_value((next() % 4) as u8).unwrap();
            edge(src, dst, kind, confidence, 1 + (next() % 9) as u32)
        })
        .collect();
    (c, edges)
}

/// The first `pairs` district pairs (i < j), each with one edge of count
/// `index + 1`.
fn district_pair_edges(city: &City, pairs: usize) -> Vec<RibbonEdge> {
    let first: Vec<u32> = city
        .districts
        .iter()
        .map(|d| city.modules[d.first_child as usize].first_child)
        .collect();
    let n = first.len();
    (0..n)
        .flat_map(|i| (i + 1..n).map(move |j| (i, j)))
        .take(pairs)
        .enumerate()
        .map(|(k, (i, j))| {
            edge(
                first[i],
                first[j],
                EdgeKind::Imports,
                Confidence::Resolved,
                k as u32 + 1,
            )
        })
        .collect()
}

#[test]
fn the_cap_holds_at_exactly_150() {
    let g = city_with_districts(20_000, 5);
    let city = &g;
    assert!(
        city.districts.len() >= 20,
        "{} districts",
        city.districts.len()
    );

    let t = RibbonTable::build(city, district_pair_edges(city, MAX_RIBBONS), &[]);
    let set = view(&t, city, Grain::District);
    assert_eq!(set.ribbons.len(), MAX_RIBBONS);
    assert_eq!(set.stats.pairs, MAX_RIBBONS as u32);
    assert_eq!((set.stats.merged_pairs, set.stats.dropped_pairs), (0, 0));

    // One more pair: the weakest (count 1) merges upward. With no regions
    // a district pair has nowhere to go, so it is dropped and counted.
    let t = RibbonTable::build(city, district_pair_edges(city, MAX_RIBBONS + 1), &[]);
    let set = view(&t, city, Grain::District);
    assert_eq!(set.ribbons.len(), MAX_RIBBONS);
    assert_eq!(set.stats.pairs, MAX_RIBBONS as u32 + 1);
    if city.regions.is_empty() {
        assert_eq!((set.stats.dropped_pairs, set.stats.dropped), (1, 1));
        assert_eq!((set.stats.dropped_top_pairs, set.stats.dropped_top), (1, 1));
        assert_eq!(set.stats.dropped_met_pairs, 0);
    }
    assert!(set.ribbons.iter().all(|r| r.count > 1));
    assert_conserved(&t, &set);

    // Any cap holds on a busy city, at both grains.
    let (gc, ge) = generated(20_000, 9);
    let t = RibbonTable::build(&gc, ge, &[]);
    for grain in [Grain::District, Grain::Module] {
        for cap in [0, 1, 7, 150] {
            let set = t.view(
                &gc,
                &ViewParams {
                    grain,
                    cap,
                    include_possible: true,
                    ..ViewParams::default()
                },
            );
            assert!(
                set.ribbons.len() <= cap,
                "{grain:?} cap {cap}: {}",
                set.ribbons.len()
            );
            assert!(set.stats.pairs as usize > cap);
            assert_conserved(&t, &set);
            // Strongest first.
            assert!(set.ribbons.windows(2).all(|w| w[0].count >= w[1].count));
        }
    }
}

#[test]
fn weak_module_highways_merge_into_their_districts_highway() {
    let city = fixture();
    use Confidence::Resolved;
    let edges = [
        edge(0, 6, EdgeKind::Imports, Resolved, 50), // M0 -> M3
        edge(2, 6, EdgeKind::Calls, Resolved, 4),    // M1 -> M3
        edge(1, 9, EdgeKind::Calls, Resolved, 2),    // M0 -> M4
        edge(3, 8, EdgeKind::Imports, Resolved, 3),  // M1 -> M4
    ];
    let t = RibbonTable::build(&city, edges, &[]);
    let set = t.view(
        &city,
        &ViewParams {
            grain: Grain::Module,
            cap: 2,
            ..ViewParams::default()
        },
    );
    // Round 1: the two weakest, M0-M4 (2) and M1-M4 (3), both lift to
    // D0-D2 (5). Round 2: M1-M3 (4) is now the weakest and lifts into it.
    let got: Vec<_> = set
        .ribbons
        .iter()
        .map(|r| (r.from, r.to, r.count, r.kind))
        .collect();
    assert_eq!(
        got,
        vec![
            (module(0), module(3), 50, EdgeKind::Imports),
            (district(0), district(2), 9, EdgeKind::Calls),
        ]
    );
    assert_eq!(set.stats.merged_pairs, 3);
    assert_eq!(set.stats.dropped_pairs, 0);
    assert_eq!(
        set.ribbons[1].control_count, 4,
        "district to district across regions"
    );
    assert_conserved(&t, &set);

    // Sibling modules meet when lifted: dropped, not merged.
    let t = RibbonTable::build(
        &city,
        [
            edge(0, 6, EdgeKind::Imports, Resolved, 50),
            edge(0, 2, EdgeKind::Imports, Resolved, 1), // M0 -> M1, both in D0
        ],
        &[],
    );
    let set = t.view(
        &city,
        &ViewParams {
            grain: Grain::Module,
            cap: 1,
            ..ViewParams::default()
        },
    );
    assert_eq!(set.ribbons.len(), 1);
    assert_eq!((set.stats.dropped_pairs, set.stats.dropped), (1, 1));
    assert_eq!((set.stats.dropped_met_pairs, set.stats.dropped_met), (1, 1));
    assert_eq!(set.stats.dropped_top_pairs, 0);
}

#[test]
fn patching_equals_a_fresh_build() {
    let (g, mut edges) = generated(5_000, 21);
    let city = &g;
    edges.sort_by_key(|e| e.src);
    let mut t = RibbonTable::build(city, edges.iter().copied(), &[3, 40]);
    let before = t.clone();

    // Replace the edges of a few sources, one source per patch.
    let mut next = edges.clone();
    for (i, src) in [0u32, 17, 999, 4_000].into_iter().enumerate() {
        let old: Vec<_> = next.iter().copied().filter(|e| e.src == src).collect();
        let new: Vec<_> = (0..i as u32 + 2)
            .map(|k| {
                edge(
                    src,
                    (src + 1 + k * 97) % 5_000,
                    EdgeKind::Calls,
                    Confidence::Likely,
                    k + 1,
                )
            })
            .collect();
        t.apply(city, &old, &new).unwrap();
        next.retain(|e| e.src != src);
        next.extend(new);
    }
    let fresh = RibbonTable::build(city, next.iter().copied(), &[3, 40]);
    assert_eq!(t, fresh);
    for grain in [Grain::District, Grain::Module] {
        assert_eq!(
            view(&t, city, grain).to_bytes(),
            view(&fresh, city, grain).to_bytes()
        );
    }

    // An old edge the table does not hold is refused and changes nothing.
    let mut u = before.clone();
    let bogus = edge(0, 4_999, EdgeKind::Generates, Confidence::Exact, 1_000_000);
    let err = u.apply(city, &[bogus], &[]);
    assert!(
        matches!(err, Err(RibbonError::NotInTable(_))) || u == before,
        "{err:?}"
    );
    assert_eq!(u, before);
    assert_eq!(
        u.apply(
            city,
            &[],
            &[edge(0, 1 << 30, EdgeKind::Imports, Confidence::Exact, 1)]
        ),
        Err(RibbonError::NoSuchBuilding(1 << 30))
    );
    assert_eq!(u, before);
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[test]
fn same_input_same_bytes() {
    let (g, edges) = generated(20_000, 77);
    let city = &g;
    let a = RibbonTable::build(city, edges.iter().copied(), &[11, 12]);
    let mut shuffled = edges.clone();
    shuffled.reverse();
    shuffled.rotate_left(1234);
    let b = RibbonTable::build(city, shuffled, &[12, 11, 12]);
    assert_eq!(a, b);
    let mut hashes = Vec::new();
    for grain in [Grain::District, Grain::Module] {
        for include_possible in [false, true] {
            let p = ViewParams {
                grain,
                include_possible,
                leave_out_hubs: true,
                ..ViewParams::default()
            };
            let (x, y) = (a.view(city, &p), b.view(city, &p));
            let bytes = x.to_bytes();
            assert_eq!(bytes, y.to_bytes());
            assert_eq!(x.stats, y.stats);
            assert_eq!(bytes.len(), x.ribbons.len() * RIBBON_BYTES);
            assert_eq!(RIBBON_BYTES, 84);
            assert_eq!(x.ribbons.len(), MAX_RIBBONS, "{grain:?}");
            hashes.push(fnv(&bytes));
        }
    }
    assert_eq!(hashes.len(), 4);
}

/// A city of whole-cell rects only: 2 regions of 6 districts of 8 modules
/// of 4 buildings. Nothing in it depends on float functions, so its
/// ribbons pin the bytes across platforms.
fn grid_city() -> City {
    let mut city = City {
        extent: (400, 300),
        ..City::default()
    };
    for r in 0..2u32 {
        city.regions
            .push(container(rect(r * 200, 0, 200, 300), NONE, r * 6, 6));
        for d in 0..6u32 {
            let di = r * 6 + d;
            let (dc, dr) = (r * 200 + 1 + (d % 2) * 99, 1 + (d / 2) * 99);
            city.districts
                .push(container(rect(dc, dr, 98, 98), r, di * 8, 8));
            for m in 0..8u32 {
                let mi = di * 8 + m;
                let (mc, mr) = (dc + 1 + (m % 4) * 24, dr + 1 + (m / 4) * 48);
                city.modules
                    .push(container(rect(mc, mr, 23, 46), di, mi * 4, 4));
                for k in 0..4u32 {
                    city.buildings.push(Building {
                        col: mc + 1 + k * 5,
                        row: mr + 1,
                        bucket: (k % 3) as u8,
                        module: mi,
                        height: 1.0,
                    });
                }
            }
        }
    }
    city
}

#[test]
fn pinned_bytes_on_every_platform() {
    let city = grid_city();
    let n = city.buildings.len() as u64;
    let mut s = 3u64;
    let mut next = move || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        s >> 33
    };
    let edges: Vec<_> = (0..4_000)
        .map(|_| {
            let src = (next() % n) as u32;
            let dst = (next() % n) as u32;
            let kind = EdgeKind::from_value((next() % 13) as u8).unwrap();
            let confidence = Confidence::from_value((next() % 4) as u8).unwrap();
            edge(src, dst, kind, confidence, 1 + (next() % 9) as u32)
        })
        .collect();
    let t = RibbonTable::build(&city, edges, &[5, 77]);
    assert_on_streets(&city, &view(&t, &city, Grain::Module));
    let mut hashes = Vec::new();
    for grain in [Grain::District, Grain::Module] {
        for include_possible in [false, true] {
            let set = t.view(
                &city,
                &ViewParams {
                    grain,
                    include_possible,
                    leave_out_hubs: true,
                    ..ViewParams::default()
                },
            );
            assert_conserved(&t, &set);
            hashes.push((set.ribbons.len(), fnv(&set.to_bytes())));
        }
    }
    // A change here must be explained in the pull request.
    assert_eq!(hashes, PINNED, "got {hashes:#x?}");
}

const PINNED: [(usize, u64); 4] = [
    (66, 0x4931_52fc_9a84_1726),
    (66, 0xea06_ce89_40ec_d92f),
    (150, 0x5433_c8b6_0947_9ffe),
    (150, 0x15c6_229e_0d03_5021),
];

/// Time to build the table and views from `atlas_graph::synth` at 100,000
/// and 1,000,000 files, laid out like the app does.
#[test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
fn timing_on_synthetic_graphs() {
    for n in [100_000u32, 1_000_000] {
        let t = Instant::now();
        let graph = atlas_graph::synth::synth_graph(n, 1);
        let t_graph = t.elapsed();
        let t = Instant::now();
        let input = common_layout(&graph);
        let t_layout = t.elapsed();
        let t = Instant::now();
        let table = atlas_scene::ribbons::graph::table_from_graph(&graph, &input, &[]);
        let t_table = t.elapsed();
        let s = table.stats();
        println!(
            "{n} files: synth {:.0} ms, layout {:.0} ms; table {:.1} ms, {} rows, {:.1} MB; edges between modules {}, inside {}, unplaced {}",
            t_graph.as_secs_f64() * 1e3,
            t_layout.as_secs_f64() * 1e3,
            t_table.as_secs_f64() * 1e3,
            table.rows(),
            table.heap_bytes() as f64 / 1e6,
            s.between,
            s.inside,
            s.unplaced,
        );
        let city = &input.source.city;
        for grain in [Grain::District, Grain::Module] {
            for include_possible in [false, true] {
                let p = ViewParams {
                    grain,
                    include_possible,
                    ..ViewParams::default()
                };
                let t = Instant::now();
                let set = table.view(city, &p);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let (cross, share) = crossing(city, &set);
                println!(
                    "  view {grain:?} possible={include_possible}: {ms:.1} ms, {} pairs, {} ribbons, {} merged, dropped {} (ends met {}, no parent {}); {cross} cross a sibling plate ({:.0}%)",
                    set.stats.pairs,
                    set.ribbons.len(),
                    set.stats.merged_pairs,
                    set.stats.dropped_pairs,
                    set.stats.dropped_met_pairs,
                    set.stats.dropped_top_pairs,
                    share * 100.0
                );
                assert!(set.ribbons.len() <= MAX_RIBBONS);
            }
        }
        // One save: a source's edges replaced.
        let file = input.graph_ix[input.graph_ix.len() / 2];
        let old = atlas_scene::ribbons::graph::edges_of(&graph, &input, file);
        let mut new = old.clone();
        for e in &mut new {
            e.count += 1;
        }
        let mut patched = table.clone();
        let t = Instant::now();
        patched.apply(city, &old, &new).unwrap();
        println!(
            "  patch one file ({} edges): {:.3} ms",
            old.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
    }
}

/// Lays out a graph's files by their folders, as `scene_stats` does.
fn common_layout(graph: &atlas_graph::Graph) -> atlas_scene::from_graph::OwnedSceneInput {
    use atlas_core::{MetricKey, NodeKind};
    use atlas_layout::districts::{Grouping, UnitRef};
    use atlas_layout::model::{FileIn, Measure};
    let mut units = Vec::new();
    let mut files = Vec::new();
    for ix in graph.nodes() {
        match graph.kind(ix) {
            NodeKind::Unit => units.push(UnitRef {
                id: graph.id(ix),
                root: graph.path(ix).to_vec(),
                role: None,
                name: graph.name(ix).to_owned(),
            }),
            NodeKind::File => files.push(FileIn {
                id: graph.id(ix),
                measure: Measure::Lines(graph.metric(MetricKey::Loc, ix).unwrap_or(100.0) as u32),
                first_commit: 0,
                path: graph.path(ix).to_vec(),
            }),
            _ => {}
        }
    }
    let plan = atlas_layout::plan_tree_named(&files, &units, &Grouping::default(), "repository");
    let layout = atlas_layout::survey(&plan.tree);
    atlas_scene::from_graph::scene_input(graph, &layout)
}

/// Changes-with edges (git history) are not dependencies: adding them to the
/// graph, whole or as a patch, leaves the table and the highways as they were
/// (#541). Tests edges still count.
#[test]
fn changes_with_edges_make_no_highway() {
    use atlas_graph::{EdgeDelta, FileEdge};
    use atlas_scene::ribbons::graph::{apply_delta, edges_of, table_from_graph};
    let graph = atlas_graph::synth::synth_graph(3_000, 7);
    let input = common_layout(&graph);
    let city = &input.source.city;
    let table = table_from_graph(&graph, &input, &[]);
    let params = ViewParams {
        grain: Grain::District,
        ..ViewParams::default()
    };
    let before = table.view(city, &params);
    assert!(!before.ribbons.is_empty(), "the fixture must have highways");

    // Give files in different modules a changes-with edge to a far file.
    let n = input.graph_ix.len();
    let mut delta = EdgeDelta::default();
    for k in 0..40 {
        let (a, b) = (
            input.graph_ix[k * 7 % n],
            input.graph_ix[(k * 7 + n / 2) % n],
        );
        if a == b {
            continue;
        }
        let mut list: Vec<FileEdge> = graph
            .out
            .row(a)
            .map(|i| FileEdge {
                dst: graph.id(graph.out.target[i]),
                kind: graph.out.kind[i],
                confidence: graph.out.confidence[i],
                count: graph.out.count[i],
            })
            .collect();
        if list.iter().any(|e| e.dst == graph.id(b)) {
            continue;
        }
        list.push(FileEdge {
            dst: graph.id(b),
            kind: EdgeKind::ChangesWith,
            confidence: Confidence::Exact,
            count: 9,
        });
        delta.files.push((graph.id(a), list));
    }
    assert!(delta.files.len() > 10);

    let mut with = graph.clone();
    with.apply_edges(&delta).unwrap();
    // The new edges are in the graph, and out of the highway edges.
    for &(src, _) in &delta.files {
        let ix = with.ix(src).unwrap();
        assert!(
            with.out
                .row(ix)
                .any(|i| with.out.kind[i] == EdgeKind::ChangesWith)
        );
        assert!(
            edges_of(&with, &input, ix)
                .iter()
                .all(|e| e.kind != EdgeKind::ChangesWith)
        );
    }

    // Built whole, and patched.
    let fresh = table_from_graph(&with, &input, &[]);
    let mut patched = table.clone();
    apply_delta(&mut patched, &graph, &input, &delta).unwrap();
    for t in [&fresh, &patched] {
        assert_eq!(t.rows(), table.rows());
        assert_eq!(t.stats(), table.stats());
        assert_eq!(t.view(city, &params), before);
    }
}
