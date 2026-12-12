//! A seeded synthetic commit history for the replay engine (story #94).
//!
//! It gives early stability numbers before real histories are read from git
//! (#96). The starting tree is a city of districts of modules of files; each
//! commit is one change batch, built from a mix meant to look like ordinary
//! development:
//!
//! - every commit edits 1 to 6 files; edits drift a file's line count by up
//!   to about an eighth, more often up than down, and favour recently
//!   touched files;
//! - a quarter of commits add 1 to 3 files, usually next to an edited file;
//! - deletions, renames inside a module and moves to another module are rare;
//! - about 1 commit in 200 moves a whole directory (a new module in another
//!   district takes every file of an old one, which empties and goes);
//! - about 1 commit in 100 is a bulk add: a new module of 10 to 60 files, or
//!   5 to 30 new files in one module.
//!
//! New files get the commit number as their first-commit time, so they sort
//! after the files already there. Nothing empties a district, and only a
//! directory move empties a module, so the generator's view of the tree stays
//! the same as the layout's. Integer arithmetic only: the same parameters
//! give the same history on every system.

use std::collections::{BTreeMap, BTreeSet};

use atlas_core::NodeId;

use crate::live::Change;
use crate::model::{ContainerIn, ContainerKind, FileIn, Measure, Role};

/// Parameters of a synthetic history. Put [`HistoryParams::describe`] in
/// every report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryParams {
    pub seed: u64,
    /// Files in the starting tree.
    pub files: u32,
    pub commits: u32,
    /// Average files per module in the starting tree (1 to `2 * n - 1`).
    pub files_per_module: u32,
    /// Modules per district in the starting tree.
    pub modules_per_district: u32,
}

impl Default for HistoryParams {
    fn default() -> Self {
        HistoryParams {
            seed: 1,
            files: 20_000,
            commits: 500,
            files_per_module: 12,
            modules_per_district: 20,
        }
    }
}

impl HistoryParams {
    /// One line naming every parameter.
    #[must_use]
    pub fn describe(&self) -> String {
        format!(
            "synthetic history: seed {}, {} files, {} commits, {} files per module, {} modules per district",
            self.seed, self.files, self.commits, self.files_per_module, self.modules_per_district
        )
    }
}

/// A starting tree and one change batch per commit.
#[derive(Clone, Debug)]
pub struct SyntheticHistory {
    pub tree: ContainerIn,
    pub commits: Vec<Vec<Change>>,
}

/// SplitMix64, as in `synthetic.rs`.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (0 when `n` is 0).
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }

    fn chance(&mut self, per_mille: u64) -> bool {
        self.below(1000) < per_mille
    }
}

/// A line count spread over every bucket, mostly small.
fn lines(rng: &mut Rng) -> u32 {
    match rng.below(10) {
        0..=4 => 1 + rng.below(25) as u32,
        5..=6 => 26 + rng.below(75) as u32,
        7..=8 => 101 + rng.below(300) as u32,
        _ => 401 + rng.below(3000) as u32,
    }
}

/// Container ids are small numbers, file ids start here.
const FIRST_FILE_ID: u64 = 1 << 32;

/// Recently touched files kept for edit locality.
const RECENT: usize = 200;

struct FileState {
    module: NodeId,
    lines: u32,
    first_commit: i64,
    path: String,
}

struct ModuleState {
    district: NodeId,
    path: String,
    files: BTreeSet<NodeId>,
}

struct DistrictState {
    path: String,
    modules: BTreeSet<NodeId>,
}

/// The generator's view of the tree.
struct State {
    rng: Rng,
    files: BTreeMap<NodeId, FileState>,
    /// Live file ids, for uniform picks; `index` maps back.
    ids: Vec<NodeId>,
    index: BTreeMap<NodeId, usize>,
    modules: BTreeMap<NodeId, ModuleState>,
    module_ids: Vec<NodeId>,
    /// Modules added by the commit being built.
    pending: Vec<NodeId>,
    districts: BTreeMap<NodeId, DistrictState>,
    recent: Vec<NodeId>,
    next_container: u64,
    next_file: u64,
    next_name: u64,
}

fn container(id: NodeId, kind: ContainerKind, path: &str, first_commit: i64) -> ContainerIn {
    ContainerIn {
        id,
        kind,
        role: Role::Library,
        pinned_order: None,
        first_commit,
        path: path.as_bytes().to_vec(),
        children: Vec::new(),
        files: Vec::new(),
    }
}

impl State {
    fn file_in(&self, id: NodeId) -> FileIn {
        let f = &self.files[&id];
        FileIn {
            id,
            measure: Measure::Lines(f.lines),
            first_commit: f.first_commit,
            path: f.path.clone().into_bytes(),
        }
    }

    fn insert_file(&mut self, id: NodeId, st: FileState) {
        self.modules
            .get_mut(&st.module)
            .expect("a known module")
            .files
            .insert(id);
        self.files.insert(id, st);
        self.index.insert(id, self.ids.len());
        self.ids.push(id);
    }

    fn remove_file(&mut self, id: NodeId) -> FileState {
        let st = self.files.remove(&id).expect("a known file");
        self.modules
            .get_mut(&st.module)
            .expect("a known module")
            .files
            .remove(&id);
        let i = self.index.remove(&id).expect("indexed");
        self.ids.swap_remove(i);
        if let Some(&moved) = self.ids.get(i) {
            self.index.insert(moved, i);
        }
        self.recent.retain(|&r| r != id);
        st
    }

    fn new_file(&mut self, module: NodeId, commit: i64) -> (NodeId, FileState) {
        let id = NodeId(self.next_file);
        self.next_file += 1;
        let path = format!("{}/n{}", self.modules[&module].path, id.0 - FIRST_FILE_ID);
        let st = FileState {
            module,
            lines: lines(&mut self.rng),
            first_commit: commit,
            path,
        };
        (id, st)
    }

    fn random_module(&mut self) -> NodeId {
        let i = self.rng.below(self.module_ids.len() as u64) as usize;
        self.module_ids[i]
    }

    fn random_district(&mut self) -> NodeId {
        let n = self.districts.len() as u64;
        let k = self.rng.below(n) as usize;
        *self.districts.keys().nth(k).expect("a district")
    }

    /// A file not in `used`: often a recent one, otherwise uniform.
    fn pick(&mut self, used: &BTreeSet<NodeId>) -> Option<NodeId> {
        for _ in 0..16 {
            let id = if !self.recent.is_empty() && self.rng.chance(600) {
                self.recent[self.rng.below(self.recent.len() as u64) as usize]
            } else {
                self.ids[self.rng.below(self.ids.len() as u64) as usize]
            };
            if !used.contains(&id) {
                return Some(id);
            }
        }
        None
    }

    fn touch(&mut self, id: NodeId) {
        self.recent.retain(|&r| r != id);
        self.recent.push(id);
        if self.recent.len() > RECENT {
            self.recent.remove(0);
        }
    }

    fn edit(&mut self, id: NodeId) -> Change {
        let old = self.files[&id].lines;
        let span = u64::from(old / 8).max(1);
        let new = if self.rng.chance(650) {
            old.saturating_add(1 + self.rng.below(span) as u32)
        } else {
            old.saturating_sub(1 + self.rng.below(span) as u32).max(1)
        };
        self.files.get_mut(&id).expect("a known file").lines = new;
        Change::Measure(id, Measure::Lines(new))
    }

    fn commit(&mut self, k: i64) -> Vec<Change> {
        let mut batch = Vec::new();
        let mut used = BTreeSet::new();
        let roll = self.rng.below(1000);
        if roll < 5 {
            if let Some(c) = self.directory_move(k, &mut used) {
                batch.push(c);
            }
        } else if roll < 15 {
            batch.extend(self.bulk_add(k, &mut used));
        }

        let edits = 1 + self.rng.below(6);
        let mut near = None;
        for _ in 0..edits {
            let Some(id) = self.pick(&used) else { break };
            used.insert(id);
            near = Some(self.files[&id].module);
            batch.push(self.edit(id));
            self.touch(id);
        }
        if self.rng.chance(250) {
            let module = match near {
                Some(m) if self.rng.chance(700) && !self.pending.contains(&m) => m,
                _ => self.random_module(),
            };
            for _ in 0..1 + self.rng.below(3) {
                let (id, st) = self.new_file(module, k);
                let parent = st.module;
                self.insert_file(id, st);
                batch.push(Change::Add(self.file_in(id), parent));
                used.insert(id);
                self.touch(id);
            }
        }
        if self.rng.chance(60)
            && let Some(id) = self.pick(&used)
            && self.modules[&self.files[&id].module].files.len() > 1
        {
            used.insert(id);
            self.remove_file(id);
            batch.push(Change::Remove(id));
        }
        if self.rng.chance(20)
            && let Some(id) = self.pick(&used)
        {
            used.insert(id);
            let name = self.next_name;
            self.next_name += 1;
            let f = self.files.get_mut(&id).expect("a known file");
            f.path = format!("{}.r{name}", f.path);
            batch.push(Change::Rename {
                id,
                new_path: f.path.clone().into_bytes(),
                new_parent: f.module,
            });
        }
        if self.rng.chance(10)
            && let Some(id) = self.pick(&used)
            && self.modules[&self.files[&id].module].files.len() > 1
        {
            let to = self.random_module();
            if to != self.files[&id].module {
                used.insert(id);
                let mut st = self.remove_file(id);
                st.module = to;
                st.path = format!("{}/m{}", self.modules[&to].path, id.0 - FIRST_FILE_ID);
                let path = st.path.clone().into_bytes();
                self.insert_file(id, st);
                batch.push(Change::Rename {
                    id,
                    new_path: path,
                    new_parent: to,
                });
            }
        }
        let mut added = std::mem::take(&mut self.pending);
        self.module_ids.append(&mut added);
        batch
    }

    /// A new module of new files, or many new files in one module.
    fn bulk_add(&mut self, k: i64, used: &mut BTreeSet<NodeId>) -> Vec<Change> {
        if self.rng.chance(500) {
            let district = self.random_district();
            let id = self.new_module(district);
            let mut c = container(id, ContainerKind::Module, &self.modules[&id].path, k);
            for _ in 0..10 + self.rng.below(51) {
                let (fid, st) = self.new_file(id, k);
                self.insert_file(fid, st);
                used.insert(fid);
                c.files.push(self.file_in(fid));
            }
            vec![Change::AddContainer(c, district)]
        } else {
            let module = self.random_module();
            (0..5 + self.rng.below(26))
                .map(|_| {
                    let (id, st) = self.new_file(module, k);
                    self.insert_file(id, st);
                    used.insert(id);
                    Change::Add(self.file_in(id), module)
                })
                .collect()
        }
    }

    /// Every file of a module moves to a new module in another district;
    /// the old module empties. Only from a district with another module,
    /// and only when no file of the module is used yet.
    fn directory_move(&mut self, k: i64, used: &mut BTreeSet<NodeId>) -> Option<Change> {
        let from = self.random_module();
        let old_district = self.modules[&from].district;
        if self.districts[&old_district].modules.len() < 2 || self.districts.len() < 2 {
            return None;
        }
        let to = loop {
            let d = self.random_district();
            if d != old_district {
                break d;
            }
        };
        let moving: Vec<NodeId> = self.modules[&from].files.iter().copied().collect();
        let id = self.new_module(to);
        let path = self.modules[&id].path.clone();
        let mut c = container(id, ContainerKind::Module, &path, k);
        for f in moving {
            let mut st = self.remove_file(f);
            let name = st.path.rsplit('/').next().unwrap_or_default().to_string();
            st.path = format!("{path}/{name}");
            st.module = id;
            self.insert_file(f, st);
            c.files.push(self.file_in(f));
            used.insert(f);
        }
        self.modules.remove(&from);
        self.module_ids.retain(|&m| m != from);
        self.districts
            .get_mut(&old_district)
            .expect("a known district")
            .modules
            .remove(&from);
        Some(Change::AddContainer(c, to))
    }

    fn new_module(&mut self, district: NodeId) -> NodeId {
        let id = NodeId(self.next_container);
        self.next_container += 1;
        let path = format!("{}/m{}", self.districts[&district].path, id.0);
        self.modules.insert(
            id,
            ModuleState {
                district,
                path,
                files: BTreeSet::new(),
            },
        );
        // Not a target for other changes until the commit that adds it is
        // applied: a batch cannot name a container it adds.
        self.pending.push(id);
        self.districts
            .get_mut(&district)
            .expect("a known district")
            .modules
            .insert(id);
        id
    }
}

/// Generates a starting tree and `p.commits` change batches.
///
/// # Panics
///
/// When `p.files` is 0 or `p.files_per_module` or `p.modules_per_district`
/// is 0.
#[must_use]
pub fn synthetic_history(p: &HistoryParams) -> SyntheticHistory {
    assert!(p.files > 0 && p.files_per_module > 0 && p.modules_per_district > 0);
    let mut st = State {
        rng: Rng(p.seed),
        files: BTreeMap::new(),
        ids: Vec::new(),
        index: BTreeMap::new(),
        modules: BTreeMap::new(),
        module_ids: Vec::new(),
        pending: Vec::new(),
        districts: BTreeMap::new(),
        recent: Vec::new(),
        next_container: 2,
        next_file: FIRST_FILE_ID,
        next_name: 0,
    };

    // The starting tree: commit times before the history (negative), with
    // ties, so path order matters too.
    let mut placed = 0u32;
    let mut d = 0u32;
    while placed < p.files {
        let did = NodeId(st.next_container);
        st.next_container += 1;
        st.districts.insert(
            did,
            DistrictState {
                path: format!("d{d}"),
                modules: BTreeSet::new(),
            },
        );
        d += 1;
        for _ in 0..p.modules_per_district {
            if placed >= p.files {
                break;
            }
            let mid = st.new_module(did);
            let n = 1 + st.rng.below(2 * u64::from(p.files_per_module) - 1) as u32;
            for _ in 0..n.min(p.files - placed) {
                let (id, mut f) = st.new_file(mid, 0);
                f.first_commit = -1 - st.rng.below(1000) as i64;
                st.insert_file(id, f);
                placed += 1;
            }
        }
    }
    st.module_ids.append(&mut st.pending);
    let mut city = container(NodeId(1), ContainerKind::City, "", -1000);
    for (&did, ds) in &st.districts {
        let mut dist = container(did, ContainerKind::District, &ds.path, -1000);
        for &mid in &ds.modules {
            let m = &st.modules[&mid];
            let mut module = container(mid, ContainerKind::Module, &m.path, -1000);
            module.files = m.files.iter().map(|&f| st.file_in(f)).collect();
            dist.children.push(module);
        }
        city.children.push(dist);
    }

    let commits = (1..=i64::from(p.commits)).map(|k| st.commit(k)).collect();
    SyntheticHistory {
        tree: city,
        commits,
    }
}
