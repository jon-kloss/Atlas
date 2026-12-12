use atlas_core::NodeId;
use atlas_layout::{
    ContainerIn, ContainerKind, CustomDistrict, FileIn, Grouping, Measure, Role, UnitRef,
    plan_tree, plan_tree_named,
};

fn files(paths: &[&str]) -> Vec<FileIn> {
    paths
        .iter()
        .enumerate()
        .map(|(i, p)| FileIn {
            id: NodeId(1000 + i as u64),
            measure: Measure::Lines(10),
            first_commit: 100 + i as i64,
            path: p.as_bytes().to_vec(),
        })
        .collect()
}

fn unit(n: u64, root: &str) -> UnitRef {
    UnitRef {
        id: NodeId(n),
        root: root.as_bytes().to_vec(),
        role: None,
        name: format!("u{n}"),
    }
}

fn paths(cs: &[ContainerIn]) -> Vec<String> {
    cs.iter()
        .map(|c| String::from_utf8_lossy(&c.path).into_owned())
        .collect()
}

fn plan(f: &[&str], u: &[UnitRef]) -> ContainerIn {
    plan_tree(&files(f), u, &Grouping::default(), "repo")
}

fn count_files(c: &ContainerIn) -> usize {
    c.files.len() + c.children.iter().map(count_files).sum::<usize>()
}

#[test]
fn empty_repository_is_a_bare_city() {
    let t = plan(&[], &[]);
    assert_eq!(t.kind, ContainerKind::City);
    assert!(t.children.is_empty() && t.files.is_empty());
}

#[test]
fn no_manifests_gives_plain_districts_by_top_folder() {
    let t = plan(&["a/x.rs", "a/sub/y.rs", "b/z.rs", "README.md"], &[]);
    assert_eq!(paths(&t.children), ["", "a", "b"]);
    assert!(t.children.iter().all(|d| d.kind == ContainerKind::District));
    let a = &t.children[1];
    assert_eq!(paths(&a.children), ["a", "a/sub"]);
    assert_eq!(a.children[0].kind, ContainerKind::Module);
    assert_eq!(a.first_commit, 100);
    let (_, names) = {
        let p = plan_tree_named(&files(&["README.md"]), &[], &Grouping::default(), "repo");
        (0, p.names)
    };
    assert_eq!(names[0].1, "repo");
}

#[test]
fn single_unit_first_level_folders_become_districts() {
    let t = plan(
        &["src/a.rs", "src/b/c.rs", "tests/t.rs", "Cargo.toml"],
        &[unit(1, "")],
    );
    assert_eq!(paths(&t.children), ["", "src", "tests"]);
    assert_eq!(t.children[0].id, NodeId(1));
    assert_eq!(paths(&t.children[1].children), ["src", "src/b"]);
}

#[test]
fn workspace_units_are_districts() {
    let t = plan(
        &["a/src/x.rs", "b/src/y.rs", "tools/z.sh"],
        &[unit(1, "a"), unit(2, "b")],
    );
    assert_eq!(paths(&t.children), ["a", "b", "tools"]);
    assert_eq!(t.children[0].id, NodeId(1));
    assert_eq!(t.children[1].id, NodeId(2));
}

#[test]
fn twenty_four_units_no_regions_twenty_five_regions() {
    let mk = |n: usize| {
        let us: Vec<UnitRef> = (0..n)
            .map(|i| unit(i as u64 + 1, &format!("pkgs/p{i:02}")))
            .collect();
        let fs: Vec<String> = (0..n).map(|i| format!("pkgs/p{i:02}/i.js")).collect();
        let fr: Vec<&str> = fs.iter().map(String::as_str).collect();
        plan(&fr, &us)
    };
    let t = mk(24);
    assert!(t.children.iter().all(|c| c.kind == ContainerKind::District));
    assert_eq!(t.children.len(), 24);
    let t = mk(25);
    assert_eq!(t.children.len(), 1);
    assert_eq!(t.children[0].kind, ContainerKind::Region);
    assert_eq!(t.children[0].path, b"pkgs");
    assert_eq!(t.children[0].children.len(), 25);
}

#[test]
fn npm_monorepo_with_thirty_packages_has_regions() {
    let mut f: Vec<String> = Vec::new();
    let mut us = Vec::new();
    for i in 0..30u64 {
        let top = if i < 15 { "apps" } else { "libs" };
        us.push(unit(i + 1, &format!("{top}/p{i}")));
        f.push(format!("{top}/p{i}/index.ts"));
    }
    f.push("README.md".into());
    let fr: Vec<&str> = f.iter().map(String::as_str).collect();
    let t = plan(&fr, &us);
    assert_eq!(paths(&t.children), ["", "apps", "libs"]);
    assert!(t.children.iter().all(|r| r.kind == ContainerKind::Region));
    assert_eq!(t.children[1].children.len(), 15);
}

#[test]
fn nested_unit_is_its_own_district_and_outer_keeps_the_rest() {
    let t = plan(
        &[
            "app/a.rs",
            "app/inner/b.rs",
            "app/inner/deep/c.rs",
            "app/lib/d.rs",
        ],
        &[unit(1, "app"), unit(2, "app/inner")],
    );
    assert_eq!(paths(&t.children), ["app", "app/inner"]);
    assert_eq!(count_files(&t.children[0]), 2);
    assert_eq!(
        paths(&t.children[1].children),
        ["app/inner", "app/inner/deep"]
    );
}

#[test]
fn custom_districts_claim_dirs_and_pin_order() {
    let g = Grouping {
        districts: vec![CustomDistrict {
            name: "Core".into(),
            dirs: vec![b"a".to_vec(), b"b/".to_vec()],
            order: Some(0),
        }],
        renames: vec![(Vec::new(), "See".into())],
    };
    let f = files(&["a/x", "b/y", "b/deep/z", "c/w"]);
    let p = plan_tree_named(&f, &[unit(1, "")], &g, "repo");
    // Unit root is still a unit: custom wins over it, the unit keeps `c`.
    let core = p
        .tree
        .children
        .iter()
        .find(|d| d.pinned_order == Some(0))
        .unwrap();
    assert_eq!(count_files(core), 3);
    assert_eq!(core.path, b"a");
    assert!(p.names.iter().any(|(id, n)| *id == core.id && n == "Core"));
    assert_eq!(p.tree.children.len(), 2);
    assert!(p.names.iter().any(|(_, n)| n == "See"));
}

#[test]
fn input_order_does_not_matter() {
    let paths_in = [
        "a/x.rs", "a/y.rs", "b/z.rs", "b/q/r.rs", "m/n.rs", "m/o/p.rs", "root.md",
    ];
    let us = [unit(1, "a"), unit(2, "m"), unit(3, "m/o")];
    let base = plan(&paths_in, &us);
    let mut fs = files(&paths_in);
    let mut u2 = us.to_vec();
    for round in 0..6 {
        fs.rotate_left(round + 1);
        let last = fs.len() - 1;
        fs.swap(0, last);
        u2.reverse();
        assert_eq!(plan_tree(&fs, &u2, &Grouping::default(), "repo"), base);
    }
}

#[test]
fn ids_are_unique_and_every_file_lands_once() {
    let t = plan(&["a/x", "a/b/y", "z"], &[unit(1, "a")]);
    let mut ids = Vec::new();
    fn walk(c: &ContainerIn, ids: &mut Vec<NodeId>) {
        ids.push(c.id);
        c.children.iter().for_each(|k| walk(k, ids));
    }
    walk(&t, &mut ids);
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n);
    assert_eq!(count_files(&t), 3);
    assert_eq!(Role::Library, t.children[0].role);
}

#[test]
fn single_unit_in_a_folder_splits_its_first_level() {
    let t = plan(
        &["svc/src/a.rs", "svc/lib.rs", "svc/tests/t.rs"],
        &[unit(1, "svc")],
    );
    assert_eq!(paths(&t.children), ["svc", "svc/src", "svc/tests"]);
}

#[test]
fn unit_swallowed_by_a_custom_district_does_not_count_toward_regions() {
    let us: Vec<UnitRef> = (0..25)
        .map(|i| unit(i + 1, &format!("p/u{i:02}")))
        .collect();
    let f: Vec<String> = (0..25).map(|i| format!("p/u{i:02}/x")).collect();
    let fr: Vec<&str> = f.iter().map(String::as_str).collect();
    let g = Grouping {
        districts: vec![CustomDistrict {
            name: "C".into(),
            dirs: vec![b"p/u00".to_vec()],
            order: None,
        }],
        renames: Vec::new(),
    };
    let t = plan_tree(&files(&fr), &us, &g, "repo");
    assert!(t.children.iter().all(|c| c.kind == ContainerKind::District));
    assert_eq!(t.children.len(), 25);
}
