//! Tile quadtree over generated cities: containment, contiguity, determinism.

use atlas_layout::{NO_NODE, Rect, SyntheticParams, TileTree, generate};

fn city(buildings: u32, seed: u64) -> atlas_layout::SyntheticCity {
    generate(&SyntheticParams {
        buildings,
        seed,
        ..SyntheticParams::default()
    })
}

fn tree(c: &atlas_layout::SyntheticCity, leaf: u32) -> TileTree {
    TileTree::build(c.extent, &c.buildings, &c.modules, &c.districts, leaf)
}

fn holds(r: Rect, col: u32, row: u32) -> bool {
    col >= r.col && row >= r.row && col - r.col < r.w && row - r.row < r.h
}

/// Every check below on one tree.
fn check(c: &atlas_layout::SyntheticCity, t: &TileTree) {
    let n = c.buildings.len();
    // Each order is a permutation.
    for (order, len) in [
        (&t.building_order, n),
        (&t.module_order, c.modules.len()),
        (&t.district_order, c.districts.len()),
    ] {
        let mut seen = vec![false; len];
        assert_eq!(order.len(), len);
        for &i in order {
            assert!(
                !std::mem::replace(&mut seen[i as usize], true),
                "index twice"
            );
        }
    }
    let root = t.nodes[0];
    assert_eq!(root.parent, NO_NODE);
    assert!(root.rect.w >= c.extent.0 && root.rect.h >= c.extent.1);
    assert_eq!(root.buildings.len() as usize, n);

    // Levels tile the node array in order and hold the right depth.
    assert_eq!(t.levels.len(), usize::from(t.leaf_depth) + 1);
    let mut next = 0;
    for (d, level) in t.levels.iter().enumerate() {
        assert_eq!(level.start, next);
        next = level.end;
        for node in &t.nodes[level.range()] {
            assert_eq!(usize::from(node.depth), d);
        }
    }
    assert_eq!(next as usize, t.nodes.len());

    for (i, node) in t.nodes.iter().enumerate() {
        assert!(node.rect.w.is_power_of_two() && node.rect.w == node.rect.h);
        // Leaves are exactly the deepest nodes.
        assert_eq!(node.is_leaf(), node.depth == t.leaf_depth, "node {i}");
        if node.depth == t.leaf_depth {
            assert_eq!(node.rect.w, t.leaf_cells);
        }
        // Containment: every object owned here has its origin inside.
        for &b in &t.building_order[node.buildings.range()] {
            let b = c.buildings[b as usize];
            assert!(holds(node.rect, b.col, b.row), "building outside node {i}");
        }
        for &m in &t.module_order[node.modules.range()] {
            let r = c.modules[m as usize].rect;
            assert!(holds(node.rect, r.col, r.row));
        }
        for &d in &t.district_order[node.districts.range()] {
            let r = c.districts[d as usize].rect;
            assert!(holds(node.rect, r.col, r.row));
        }
        assert!(
            i == 0
                || !node.buildings.is_empty()
                || !node.modules.is_empty()
                || !node.districts.is_empty(),
            "empty node {i}"
        );
        // Contiguity: the children's ranges are consecutive and add up to
        // the parent's, children sit in their quadrant in Z order.
        if !node.is_leaf() {
            let kids = &t.nodes[node.children().range()];
            let mut b = node.buildings.start;
            let mut m = node.modules.start;
            let mut d = node.districts.start;
            let mut last_q = None;
            for k in kids {
                assert_eq!(k.parent as usize, i);
                assert!(node.rect.contains(k.rect));
                assert!(last_q < Some(k.quadrant));
                last_q = Some(k.quadrant);
                assert_eq!(k.buildings.start, b);
                assert_eq!(k.modules.start, m);
                assert_eq!(k.districts.start, d);
                (b, m, d) = (k.buildings.end, k.modules.end, k.districts.end);
            }
            assert_eq!(
                (b, m, d),
                (node.buildings.end, node.modules.end, node.districts.end)
            );
        }
    }
}

#[test]
fn tiles_contain_and_partition_a_mid_city() {
    let c = city(50_000, 7);
    for leaf in [16, 64, 256] {
        check(&c, &tree(&c, leaf));
    }
}

#[test]
fn tiles_handle_tiny_cities() {
    for n in [0, 1, 2, 30, 1000] {
        let c = city(n, 3);
        check(&c, &tree(&c, 64));
    }
}

#[test]
fn tiles_are_deterministic() {
    let c = city(20_000, 11);
    assert_eq!(tree(&c, 64), tree(&c, 64));
}

/// The building order sorts by leaf, so buildings of one leaf are adjacent
/// and leaves appear in Morton order: walking leaves in node order visits
/// the building order front to back.
#[test]
fn leaves_walk_the_building_order() {
    let c = city(30_000, 5);
    let t = tree(&c, 32);
    let leaves = t.levels[usize::from(t.leaf_depth)];
    let mut next = 0;
    for node in &t.nodes[leaves.range()] {
        assert_eq!(node.buildings.start, next);
        next = node.buildings.end;
    }
    assert_eq!(next as usize, c.buildings.len());
}
