//! Districts, regions and modules (SDD 4.1 "Districts", 4.3, 21).
//!
//! [`plan_tree`] turns the file list, the discovered units and the
//! `atlas.toml` grouping into the container tree the survey packs:
//! city, optional regions, districts, modules, files. It is pure: no I/O,
//! no hash-map iteration, and the same input in any order gives the same
//! tree.
//!
//! Rules, in order:
//!
//! 1. A custom district of the [`Grouping`] claims the files under its
//!    directories first (the deepest claiming directory wins).
//! 2. Every other file belongs to the deepest unit whose root holds it, so a
//!    nested unit is its own district and the outer unit keeps the rest.
//! 3. Files in no unit form one plain district per top-level folder; files
//!    in the repository root form one district named after the repository.
//! 4. With exactly one unit and no other district, the unit's first-level
//!    folders become the districts (files directly in the unit root form
//!    one more, the unit's own).
//! 5. With more than [`MAX_UNITS_WITHOUT_REGIONS`] units, districts are
//!    grouped into regions by top-level folder.
//! 6. Inside a district every directory that directly holds files is one
//!    module; files in the district's own folder form its root module.
//! 7. A container's `first_commit` is the minimum over its files and its
//!    `path` is its directory.
//!
//! Ids: a unit district takes the id of its unit. Every other container id
//! is derived from its path, a role word and its kind with
//! [`NodeId::derive`] (a custom district uses its name), and made unique
//! with [`NodeId::derive_salted`]. The names of districts and regions,
//! with `atlas.toml` renames applied, come from [`plan_tree_named`].

use std::collections::{BTreeMap, HashMap, HashSet};

use atlas_core::{NodeId, NodeKind, RepoPath};

use crate::model::{ContainerIn, ContainerKind, FileIn, Role};

/// SDD 4.1: more units than this are grouped into regions.
pub const MAX_UNITS_WITHOUT_REGIONS: usize = 24;

/// A unit as the planner needs it (from the walk's `Unit`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnitRef {
    /// Node id of the unit; also the id of its district.
    pub id: NodeId,
    /// The unit's folder as `/`-separated bytes; empty for the repository root.
    pub root: Vec<u8>,
    /// `None` until archetypes exist (M3): treated as [`Role::Library`].
    pub role: Option<Role>,
    pub name: String,
}

/// A district named in `atlas.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomDistrict {
    pub name: String,
    /// Directories it claims, with their subdirectories.
    pub dirs: Vec<Vec<u8>>,
    /// Pinned place among its siblings (SDD 4.3 step 1).
    pub order: Option<u32>,
}

/// The grouping part of `atlas.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Grouping {
    pub districts: Vec<CustomDistrict>,
    /// A district or region folder and the name to show for it.
    pub renames: Vec<(Vec<u8>, String)>,
}

/// The tree plus the display name of every district and region, sorted by id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DistrictPlan {
    pub tree: ContainerIn,
    pub names: Vec<(NodeId, String)>,
}

/// The container tree for `files` (SDD 4.1). An empty list gives a city with
/// no children. See the module documentation for the rules.
#[must_use]
pub fn plan_tree(
    files: &[FileIn],
    units: &[UnitRef],
    grouping: &Grouping,
    repo_name: &str,
) -> ContainerIn {
    plan_tree_named(files, units, grouping, repo_name).tree
}

/// As [`plan_tree`], with the names of districts and regions.
#[must_use]
pub fn plan_tree_named(
    files: &[FileIn],
    units: &[UnitRef],
    grouping: &Grouping,
    repo_name: &str,
) -> DistrictPlan {
    Planner::new(units, grouping, repo_name).run(files)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Owner {
    Custom(usize),
    Unit(usize),
    /// Outside every unit and custom district.
    Plain,
}

struct District<'a> {
    id: NodeId,
    role: Role,
    pinned: Option<u32>,
    path: Vec<u8>,
    name: String,
    files: Vec<&'a FileIn>,
}

struct Planner<'a> {
    units: Vec<&'a UnitRef>,
    grouping: &'a Grouping,
    repo_name: &'a str,
    unit_at: HashMap<&'a [u8], usize>,
    custom_at: HashMap<&'a [u8], usize>,
    used: HashSet<NodeId>,
}

fn dir_of(path: &[u8]) -> &[u8] {
    path.iter()
        .rposition(|&b| b == b'/')
        .map_or(&[][..], |i| &path[..i])
}

fn top_of(dir: &[u8]) -> &[u8] {
    dir.split(|&b| b == b'/').next().unwrap_or(&[])
}

fn trim(dir: &[u8]) -> &[u8] {
    let mut d = dir;
    while let [rest @ .., b'/'] = d {
        d = rest;
    }
    d
}

/// The directory and each ancestor, deepest first, ending with the root.
fn ancestors(dir: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut cur = Some(dir);
    std::iter::from_fn(move || {
        let d = cur?;
        cur = if d.is_empty() { None } else { Some(dir_of(d)) };
        Some(d)
    })
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

impl<'a> Planner<'a> {
    fn new(units: &'a [UnitRef], grouping: &'a Grouping, repo_name: &'a str) -> Self {
        let mut units: Vec<&UnitRef> = units.iter().collect();
        units.sort_by(|a, b| (&a.root, a.id).cmp(&(&b.root, b.id)));
        let mut unit_at = HashMap::new();
        for (i, u) in units.iter().enumerate() {
            unit_at.entry(trim(&u.root)).or_insert(i);
        }
        let mut custom_at = HashMap::new();
        for (i, c) in grouping.districts.iter().enumerate() {
            for d in &c.dirs {
                let d = trim(d);
                if !d.is_empty() {
                    custom_at.entry(d).or_insert(i);
                }
            }
        }
        Planner {
            units,
            grouping,
            repo_name,
            unit_at,
            custom_at,
            used: HashSet::new(),
        }
    }

    fn unique(&mut self, path: &[u8], qualified: &str, kind: NodeKind) -> NodeId {
        // A path that is not valid for `RepoPath` (it never is, from the
        // walk) falls back to the root so ids stay total.
        let p = RepoPath::from_bytes(path.to_vec()).unwrap_or_default();
        let mut id = NodeId::derive(&p, qualified, kind);
        let mut salt = 0u32;
        while !self.used.insert(id) {
            salt += 1;
            id = NodeId::derive_salted(&p, qualified, kind, salt);
        }
        id
    }

    fn owner_of(&self, path: &[u8]) -> Owner {
        let dir = dir_of(path);
        for d in ancestors(dir) {
            if let Some(&i) = self.custom_at.get(d) {
                return Owner::Custom(i);
            }
        }
        for d in ancestors(dir) {
            if let Some(&i) = self.unit_at.get(d) {
                return Owner::Unit(i);
            }
        }
        Owner::Plain
    }

    fn run(mut self, files: &'a [FileIn]) -> DistrictPlan {
        // Reserve the unit ids first so derived ids never take one.
        for u in &self.units {
            self.used.insert(u.id);
        }
        let mut sorted: Vec<&FileIn> = files.iter().collect();
        sorted.sort_by(|a, b| (&a.path, a.id).cmp(&(&b.path, b.id)));

        let mut groups: BTreeMap<Owner, Vec<&FileIn>> = BTreeMap::new();
        let mut plain: BTreeMap<Vec<u8>, Vec<&FileIn>> = BTreeMap::new();
        for f in sorted {
            match self.owner_of(&f.path) {
                Owner::Plain => plain
                    .entry(top_of(dir_of(&f.path)).to_vec())
                    .or_default()
                    .push(f),
                o => groups.entry(o).or_default().push(f),
            }
        }

        let mut districts: Vec<District> = Vec::new();
        let single_unit = self.units.len() == 1
            && plain.is_empty()
            && groups.keys().all(|o| matches!(o, Owner::Unit(_)));
        for (owner, fs) in groups {
            match owner {
                Owner::Custom(i) => {
                    let c = &self.grouping.districts[i];
                    let path = c
                        .dirs
                        .iter()
                        .map(|d| trim(d))
                        .filter(|d| !d.is_empty())
                        .min()
                        .unwrap_or(&[])
                        .to_vec();
                    let id = self.unique(&path, &format!("district:{}", c.name), NodeKind::Module);
                    districts.push(District {
                        id,
                        role: Role::Library,
                        pinned: c.order,
                        path,
                        name: c.name.clone(),
                        files: fs,
                    });
                }
                Owner::Unit(i) => {
                    let u = self.units[i];
                    let root = trim(&u.root).to_vec();
                    if single_unit {
                        self.split_first_level(u, &root, fs, &mut districts);
                    } else {
                        districts.push(District {
                            id: u.id,
                            role: u.role.unwrap_or(Role::Library),
                            pinned: None,
                            path: root,
                            name: u.name.clone(),
                            files: fs,
                        });
                    }
                }
                Owner::Plain => {}
            }
        }
        for (top, fs) in plain {
            let id = self.unique(&top, "district", NodeKind::Module);
            let name = if top.is_empty() {
                self.repo_name.to_string()
            } else {
                lossy(&top)
            };
            districts.push(District {
                id,
                role: Role::Library,
                pinned: None,
                path: top,
                name,
                files: fs,
            });
        }

        self.assemble(districts)
    }

    /// Rule 4: the first-level folders of the only unit become districts.
    fn split_first_level(
        &mut self,
        unit: &UnitRef,
        root: &[u8],
        files: Vec<&'a FileIn>,
        out: &mut Vec<District<'a>>,
    ) {
        let role = unit.role.unwrap_or(Role::Library);
        let mut by_first: BTreeMap<Vec<u8>, Vec<&FileIn>> = BTreeMap::new();
        for f in files {
            let rel = if root.is_empty() {
                &f.path[..]
            } else {
                &f.path[root.len() + 1..]
            };
            let first = match rel.iter().position(|&b| b == b'/') {
                Some(i) => rel[..i].to_vec(),
                None => Vec::new(),
            };
            by_first.entry(first).or_default().push(f);
        }
        for (first, fs) in by_first {
            if first.is_empty() {
                out.push(District {
                    id: unit.id,
                    role,
                    pinned: None,
                    path: root.to_vec(),
                    name: unit.name.clone(),
                    files: fs,
                });
            } else {
                let mut path = root.to_vec();
                if !path.is_empty() {
                    path.push(b'/');
                }
                path.extend_from_slice(&first);
                let id = self.unique(&path, "district", NodeKind::Module);
                out.push(District {
                    id,
                    role,
                    pinned: None,
                    name: lossy(&first),
                    path,
                    files: fs,
                });
            }
        }
    }

    fn assemble(mut self, districts: Vec<District<'a>>) -> DistrictPlan {
        let unit_districts = districts
            .iter()
            .filter(|d| self.units.iter().any(|u| u.id == d.id))
            .count();
        let regions = unit_districts > MAX_UNITS_WITHOUT_REGIONS;
        let mut names: Vec<(NodeId, String)> = Vec::new();
        let mut built: Vec<(Vec<u8>, ContainerIn)> = Vec::new();
        for d in districts {
            let c = self.district(d, &mut names);
            built.push((top_of(&c.path).to_vec(), c));
        }

        let children = if regions {
            let mut by_top: BTreeMap<Vec<u8>, Vec<ContainerIn>> = BTreeMap::new();
            for (top, c) in built {
                by_top.entry(top).or_default().push(c);
            }
            let mut out = Vec::new();
            for (top, mut kids) in by_top {
                sort_children(&mut kids);
                let id = self.unique(&top, "region", NodeKind::Region);
                let name = if top.is_empty() {
                    self.repo_name.to_string()
                } else {
                    lossy(&top)
                };
                names.push((id, self.renamed(&top, name)));
                out.push(ContainerIn {
                    id,
                    kind: ContainerKind::Region,
                    role: Role::Library,
                    pinned_order: None,
                    first_commit: min_commit(&kids),
                    path: top,
                    children: kids,
                    files: Vec::new(),
                });
            }
            out
        } else {
            built.into_iter().map(|(_, c)| c).collect()
        };
        let mut children = children;
        sort_children(&mut children);

        let id = self.unique(&[], "city", NodeKind::Region);
        names.sort_by_key(|n| n.0);
        DistrictPlan {
            tree: ContainerIn {
                id,
                kind: ContainerKind::City,
                role: Role::Library,
                pinned_order: None,
                first_commit: min_commit(&children),
                path: Vec::new(),
                children,
                files: Vec::new(),
            },
            names,
        }
    }

    /// A rename applies to the container at that folder; with regions, to
    /// the region and to a district at the same folder alike.
    fn renamed(&self, path: &[u8], default: String) -> String {
        self.grouping
            .renames
            .iter()
            .find(|(p, _)| trim(p) == path)
            .map_or(default, |(_, n)| n.clone())
    }

    /// Rule 6: one module per directory that directly holds files.
    fn district(&mut self, d: District<'a>, names: &mut Vec<(NodeId, String)>) -> ContainerIn {
        let mut by_dir: BTreeMap<&[u8], Vec<&FileIn>> = BTreeMap::new();
        for f in d.files {
            by_dir.entry(dir_of(&f.path)).or_default().push(f);
        }
        let mut modules = Vec::new();
        for (dir, fs) in by_dir {
            let id = self.unique(dir, "module", NodeKind::Module);
            let files: Vec<FileIn> = fs.into_iter().cloned().collect();
            modules.push(ContainerIn {
                id,
                kind: ContainerKind::Module,
                role: d.role,
                pinned_order: None,
                first_commit: files
                    .iter()
                    .map(|f| f.first_commit)
                    .min()
                    .unwrap_or(i64::MAX),
                path: dir.to_vec(),
                children: Vec::new(),
                files,
            });
        }
        sort_children(&mut modules);
        names.push((d.id, self.renamed(&d.path, d.name)));
        ContainerIn {
            id: d.id,
            kind: ContainerKind::District,
            role: d.role,
            pinned_order: d.pinned,
            first_commit: min_commit(&modules),
            path: d.path,
            children: modules,
            files: Vec::new(),
        }
    }
}

fn min_commit(children: &[ContainerIn]) -> i64 {
    children
        .iter()
        .map(|c| c.first_commit)
        .min()
        .unwrap_or(i64::MAX)
}

fn sort_children(v: &mut [ContainerIn]) {
    v.sort_by(|a, b| (&a.path, a.id).cmp(&(&b.path, b.id)));
}
