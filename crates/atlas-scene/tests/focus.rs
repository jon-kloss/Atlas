//! Focus ribbons (#536, SDD 6.5): exact connections of one selection,
//! the 150 cap grouping far ends by container, routing from a building,
//! Possible edges left out, direction and determinism.

use atlas_core::{Confidence, EdgeKind};
use atlas_layout::{Building, City, Container, NONE, Rect, SyntheticParams, generate};
use atlas_scene::ribbons::focus::{FocusEdge, FocusParams, focus_ribbons};
use atlas_scene::ribbons::{ConfidenceClass, ContainerLevel, ContainerRef, Direction, MAX_RIBBONS};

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

fn fe(other: u32, outbound: bool, kind: EdgeKind, confidence: Confidence, count: u32) -> FocusEdge {
    FocusEdge {
        other,
        outbound,
        kind,
        confidence,
        count,
    }
}

fn building(i: u32) -> ContainerRef {
    ContainerRef::new(ContainerLevel::Building, i)
}

fn district(i: u32) -> ContainerRef {
    ContainerRef::new(ContainerLevel::District, i)
}

#[test]
fn a_building_gets_one_exact_ribbon_per_far_building() {
    let city = fixture();
    use Confidence::*;
    use EdgeKind::*;
    // Building 0 (M0, D0, R0) uses 6 (M3, D2, R1) twice over, 2 (M1) and
    // 1 (its own module); 9 (M4) uses it.
    let edges = [
        fe(6, true, Imports, Resolved, 3),
        fe(6, true, Calls, Likely, 1),
        fe(2, true, Calls, Likely, 5),
        fe(9, false, UsesType, Exact, 2),
        fe(1, true, Imports, Resolved, 4),
        fe(0, true, Imports, Resolved, 1),
        fe(8, false, Imports, Possible, 9),
    ];
    let set = focus_ribbons(&city, building(0), &edges, &FocusParams::default());
    let s = set.stats;
    assert_eq!(s.far, 4, "{s:?}");
    assert_eq!(s.left_out_possible, 9);
    assert_eq!(s.inside, 1, "the building itself");
    assert_eq!((s.grouped, s.dropped_ends), (0, 0));
    let far: Vec<ContainerRef> = set
        .ribbons
        .iter()
        .map(|r| if r.from == building(0) { r.to } else { r.from })
        .collect();
    // Strongest first, then by end.
    assert_eq!(far, [building(2), building(1), building(6), building(9)]);
    let r1 = set.ribbons.iter().find(|r| r.to == building(1)).unwrap();
    assert_eq!(
        r1.control_count, 0,
        "a neighbour in the same module: straight"
    );
    let r6 = set.ribbons.iter().find(|r| r.to == building(6)).unwrap();
    assert_eq!(r6.from, building(0));
    assert_eq!(
        (r6.count, r6.kind, r6.direction),
        (4, Imports, Direction::Forward)
    );
    assert_eq!(r6.class, ConfidenceClass::Solid);
    // Up through M0, D0 and R0's exits, down through R1, D2 and M3's.
    assert_eq!(r6.control_count, 6);
    let r2 = set.ribbons.iter().find(|r| r.to == building(2)).unwrap();
    assert_eq!(r2.class, ConfidenceClass::Thin);
    // Two modules of one district: M0's exit, then M1's.
    assert_eq!(r2.control_count, 2);
    let r9 = set.ribbons.iter().find(|r| r.to == building(9)).unwrap();
    assert_eq!(r9.direction, Direction::Backward, "9 uses the focus");
    // The ribbon starts at the building's centre.
    let b = city.buildings[0];
    let side = atlas_layout::Bucket(b.bucket).side() as f32;
    assert_eq!(
        r6.ends[0],
        [b.col as f32 + side / 2.0, b.row as f32 + side / 2.0]
    );
}

#[test]
fn possible_edges_come_in_with_the_toggle_and_draw_dashed() {
    let city = fixture();
    let edges = [
        fe(8, false, EdgeKind::Imports, Confidence::Possible, 9),
        fe(8, true, EdgeKind::Imports, Confidence::Resolved, 1),
    ];
    let off = focus_ribbons(&city, building(0), &edges, &FocusParams::default());
    assert_eq!(off.ribbons.len(), 1);
    assert_eq!(off.ribbons[0].class, ConfidenceClass::Solid);
    assert_eq!(off.ribbons[0].direction, Direction::Forward);
    let on = focus_ribbons(
        &city,
        building(0),
        &edges,
        &FocusParams {
            include_possible: true,
            ..FocusParams::default()
        },
    );
    assert_eq!(on.stats.left_out_possible, 0);
    let r = on.ribbons[0];
    assert_eq!(
        (r.count, r.class, r.direction),
        (10, ConfidenceClass::Dashed, Direction::Both)
    );
}

#[test]
fn a_container_focus_leaves_out_its_own_buildings() {
    let city = fixture();
    // D0 holds M0 and M1: buildings 0 to 3.
    let edges = [
        fe(2, true, EdgeKind::Imports, Confidence::Resolved, 5),
        fe(4, true, EdgeKind::Imports, Confidence::Resolved, 2),
        fe(7, false, EdgeKind::Calls, Confidence::Resolved, 1),
    ];
    let set = focus_ribbons(&city, district(0), &edges, &FocusParams::default());
    assert_eq!(set.stats.inside, 5);
    assert_eq!(set.ribbons.len(), 2);
    for r in &set.ribbons {
        // Districts order before buildings.
        assert_eq!(r.from, district(0));
    }
}

#[test]
fn past_the_cap_weak_far_ends_group_by_their_container() {
    let city = fixture();
    // Building 0 linked to every other building; the cap is 3.
    let edges: Vec<FocusEdge> = (1..10)
        .map(|b| fe(b, true, EdgeKind::Imports, Confidence::Resolved, b))
        .collect();
    let p = FocusParams {
        cap: 3,
        ..FocusParams::default()
    };
    let set = focus_ribbons(&city, building(0), &edges, &p);
    assert!(set.ribbons.len() <= 3, "{:?}", set.ribbons.len());
    assert!(set.stats.grouped > 0);
    let drawn: u64 = set.ribbons.iter().map(|r| u64::from(r.count)).sum();
    let all: u64 = (1..10).sum();
    assert_eq!(drawn + set.stats.dropped, all, "{:?}", set.stats);
    // Building 1 shares the focus's module: grouping it meets the focus.
    assert!(set.stats.dropped >= 1);
    // Weak far ends became containers (which order before buildings, so
    // they are the ribbon's `from`).
    assert!(
        set.ribbons
            .iter()
            .any(|r| r.from.level() != ContainerLevel::Building)
    );
    for r in &set.ribbons {
        assert!(r.from == building(0) || r.to == building(0), "{r:?}");
    }
    // Same input, same output.
    assert_eq!(set, focus_ribbons(&city, building(0), &edges, &p));
}

#[test]
fn the_cap_holds_on_a_large_city() {
    let city = generate(&SyntheticParams {
        buildings: 20_000,
        seed: 7,
        ..SyntheticParams::default()
    });
    let n = city.buildings.len() as u32;
    let edges: Vec<FocusEdge> = (1..n)
        .step_by(7)
        .map(|b| {
            fe(
                b,
                b % 2 == 0,
                EdgeKind::Calls,
                Confidence::Resolved,
                1 + b % 5,
            )
        })
        .collect();
    let set = focus_ribbons(&city, building(0), &edges, &FocusParams::default());
    assert!(set.ribbons.len() <= MAX_RIBBONS);
    assert!(set.stats.far as usize > MAX_RIBBONS);
    let drawn: u64 = set.ribbons.iter().map(|r| u64::from(r.count)).sum();
    let all: u64 = edges.iter().map(|e| u64::from(e.count)).sum();
    assert_eq!(drawn + set.stats.dropped + set.stats.inside, all);
}
