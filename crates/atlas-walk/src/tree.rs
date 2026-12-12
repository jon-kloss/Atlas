//! The containment tree of units, modules (directories) and files
//! (SDD 5.1, 18.4: `node.parent`).

use std::collections::{BTreeSet, HashMap};

use atlas_core::RepoPath;

use crate::FileEntry;
use crate::units::Unit;

/// What contains a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parent {
    /// Nothing: a file or directory directly under the repository root and
    /// outside every unit, or a unit that no other unit encloses.
    None,
    /// Index into [`Tree::units`].
    Unit(usize),
    /// Index into [`Tree::modules`].
    Module(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub path: RepoPath,
    pub parent: Parent,
    /// The innermost unit containing this directory.
    pub unit: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    /// The units given, sorted by root.
    pub units: Vec<Unit>,
    /// Parent of each unit: the module or unit of the enclosing unit that
    /// holds its folder, or `None` for a unit outside every other unit.
    pub unit_parent: Vec<Parent>,
    /// Directories that are neither a unit root nor the repository root and
    /// hold a file or a nested unit, sorted by path.
    pub modules: Vec<Module>,
    /// Indexed like the `files` given to [`build_tree`].
    pub file_parent: Vec<Parent>,
    /// Innermost unit of each file, indexed like `files`.
    pub file_unit: Vec<Option<usize>>,
}

struct Scopes<'a> {
    roots: &'a HashMap<RepoPath, usize>,
    memo: HashMap<RepoPath, Option<usize>>,
}

impl Scopes<'_> {
    /// Innermost unit containing the directory `d` (a unit root contains
    /// itself).
    fn of(&mut self, d: &RepoPath) -> Option<usize> {
        if let Some(i) = self.roots.get(d) {
            return Some(*i);
        }
        let parent = d.parent()?;
        if let Some(s) = self.memo.get(d) {
            return *s;
        }
        let s = self.of(&parent);
        self.memo.insert(d.clone(), s);
        s
    }
}

pub fn build_tree(files: &[FileEntry], units: &[Unit]) -> Tree {
    let mut units: Vec<Unit> = units.to_vec();
    units.sort_by(|a, b| a.root.cmp(&b.root));
    let roots: HashMap<RepoPath, usize> = units
        .iter()
        .enumerate()
        .map(|(i, u)| (u.root.clone(), i))
        .collect();
    let mut scopes = Scopes {
        roots: &roots,
        memo: HashMap::new(),
    };

    let dirs: Vec<Option<RepoPath>> = files
        .iter()
        .map(|f| {
            RepoPath::from_rel_os(&f.rel_path)
                .ok()
                .and_then(|p| p.parent())
        })
        .collect();

    // Modules: every directory from a file up to its unit root or the
    // repository root, and from a nested unit up to the enclosing unit.
    let mut wanted: BTreeSet<RepoPath> = BTreeSet::new();
    let add_chain = |mut d: RepoPath, wanted: &mut BTreeSet<RepoPath>| {
        while !d.is_root() && !roots.contains_key(&d) {
            let up = d.parent().unwrap_or_default();
            if !wanted.insert(d) {
                break;
            }
            d = up;
        }
    };
    for d in dirs.iter().flatten() {
        add_chain(d.clone(), &mut wanted);
    }
    let mut unit_enclosing = Vec::with_capacity(units.len());
    for u in &units {
        let enclosing = u.root.parent().and_then(|p| scopes.of(&p).map(|_| p));
        if let Some(p) = &enclosing {
            add_chain(p.clone(), &mut wanted);
        }
        unit_enclosing.push(enclosing);
    }
    let module_index: HashMap<&RepoPath, usize> =
        wanted.iter().enumerate().map(|(i, p)| (p, i)).collect();

    let parent_of_dir = |d: &RepoPath| -> Parent {
        if let Some(i) = roots.get(d) {
            Parent::Unit(*i)
        } else if let Some(i) = module_index.get(d) {
            Parent::Module(*i)
        } else {
            Parent::None
        }
    };

    let modules: Vec<Module> = wanted
        .iter()
        .map(|p| Module {
            path: p.clone(),
            parent: p.parent().map_or(Parent::None, |d| parent_of_dir(&d)),
            unit: scopes.of(p),
        })
        .collect();
    let unit_parent = unit_enclosing
        .iter()
        .map(|e| e.as_ref().map_or(Parent::None, &parent_of_dir))
        .collect();
    let (file_parent, file_unit) = dirs
        .iter()
        .map(|d| match d {
            Some(d) => (parent_of_dir(d), scopes.of(d)),
            None => (Parent::None, None),
        })
        .unzip();
    Tree {
        units,
        unit_parent,
        modules,
        file_parent,
        file_unit,
    }
}
