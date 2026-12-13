//! A seeded synthetic dependency graph, built in memory without SQLite, for
//! the blast-radius benchmark and tests of later queries.
//!
//! The graph has a containment tree (units, each holding modules, each
//! holding files; units are the roots) and file-to-file dependency edges
//! with a heavy-tailed in-degree: a few hub files that many files depend on,
//! many leaves nothing depends on. The same `(files, seed, params)` always
//! gives the same graph, on any platform: only integer arithmetic is used.
//!
//! **Every parameter is an assumption** (nothing could measure a real
//! repository's ratios when this was written; no test repository with
//! 100,000 files has edges before M3). The defaults in [`SynthParams`] are
//! guesses of a plausible shape, to be replaced by measured ratios once a
//! resolver runs over real repositories. Treat timings on this graph as the
//! shape of the cost, not a prediction for a given codebase.
//!
//! | parameter | default | meaning |
//! | --- | --- | --- |
//! | `files_per_module` | 25 | files in a module (the last may hold fewer) |
//! | `modules_per_unit` | 32 | modules in a unit, so 800 files per unit |
//! | `avg_out_degree` | 6 | mean dependencies of a file (geometric, at most 64) |
//! | `module_share_pct` | 60 | edges to a file of the same module |
//! | `unit_share_pct` | 25 | edges to another module of the same unit |
//! | (the rest) | 15 | edges to another unit (cross-unit) |
//! | `hubs` | files / 1000, at least 1 | files that cross-unit edges favour |
//! | `test_every` | 10 | one file in this many is a test; nothing depends on it |
//! | `possible_pct` | 8 | edges of confidence Possible |
//!
//! Other shares are fixed: of the dependency edges 70 % are imports, 15 %
//! calls, 10 % uses-type and 5 % inherits; confidence is Possible
//! `possible_pct` %, then Likely 12 %, Exact 20 % and the rest Resolved;
//! every test file also has one `Tests` edge (not a dependency kind) to a
//! file of its module.
//!
//! Inside a module or a unit, targets are drawn with a bias to the first
//! files of the pool (the minimum of three uniform draws), which makes the
//! in-degree heavy-tailed. There are no regions: with more than 24 units a
//! real repository would group them.

use atlas_core::{
    Confidence, EdgeKind, FileKind, Lang, NodeFlags, NodeId, NodeKind, RepoPath, Subkind,
};

use crate::memory::csr::{Csr, EdgeIx};
use crate::memory::{Graph, Ix, NONE};
use crate::write::NodeRow;

/// Shape of a synthetic graph. See the module docs for what each means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SynthParams {
    pub files: u32,
    pub seed: u64,
    pub files_per_module: u32,
    pub modules_per_unit: u32,
    pub avg_out_degree: u32,
    pub module_share_pct: u32,
    pub unit_share_pct: u32,
    /// `None`: files / 1000, at least 1.
    pub hubs: Option<u32>,
    pub test_every: u32,
    pub possible_pct: u32,
}

impl SynthParams {
    pub fn new(files: u32, seed: u64) -> SynthParams {
        SynthParams {
            files,
            seed,
            files_per_module: 25,
            modules_per_unit: 32,
            avg_out_degree: 6,
            module_share_pct: 60,
            unit_share_pct: 25,
            hubs: None,
            test_every: 10,
            possible_pct: 8,
        }
    }
}

/// A synthetic graph of `files` files with the default parameters.
pub fn synth_graph(files: u32, seed: u64) -> Graph {
    synth_with(&SynthParams::new(files, seed))
}

struct Rng(u64);

fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mix(self.0)
    }

    /// Uniform in `0..n` (`n > 0`); the bias of the modulo is irrelevant here.
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 11) % n
    }

    /// In `0..n`, skewed to low values: the minimum of three draws.
    fn skewed(&mut self, n: u64) -> u64 {
        self.below(n).min(self.below(n)).min(self.below(n))
    }
}

/// Build the graph for `p`. Deterministic.
pub fn synth_with(p: &SynthParams) -> Graph {
    let files = p.files.max(1) as u64;
    let fpm = p.files_per_module.max(1) as u64;
    let mpu = p.modules_per_unit.max(1) as u64;
    let modules = files.div_ceil(fpm);
    let units = modules.div_ceil(mpu);
    let (nu, nm) = (units as usize, modules as usize);
    let total = nu + nm + files as usize;
    // Logical numbering: units, then modules, then files.
    let unit_of_module = |m: u64| (m / mpu) as usize;
    let module_of_file = |f: u64| f / fpm;
    let ids: Vec<NodeId> = (0..total as u64)
        .map(|i| NodeId(mix(p.seed.wrapping_add(i))))
        .collect();
    let mut order: Vec<u32> = (0..total as u32).collect();
    order.sort_unstable_by_key(|&l| ids[l as usize].as_i64());
    let mut ix_of = vec![0 as Ix; total];
    for (ix, &l) in order.iter().enumerate() {
        ix_of[l as usize] = ix as Ix;
    }
    let is_test = |f: u64| p.test_every > 0 && f % p.test_every as u64 == p.test_every as u64 - 1;

    let mut g = Graph::default();
    for &l in &order {
        let l = l as usize;
        let (kind, parent, name, path, subkind, flags, lang) = if l < nu {
            let n = format!("u{l}");
            (
                NodeKind::Unit,
                None,
                n.clone(),
                n,
                Subkind(0),
                NodeFlags::EMPTY,
                Lang::Other,
            )
        } else if l < nu + nm {
            let m = (l - nu) as u64;
            let u = unit_of_module(m);
            (
                NodeKind::Module,
                Some(u),
                format!("m{m}"),
                format!("u{u}/m{m}"),
                Subkind(0),
                NodeFlags::EMPTY,
                Lang::Other,
            )
        } else {
            let f = (l - nu - nm) as u64;
            let m = module_of_file(f);
            let u = unit_of_module(m);
            let test = is_test(f);
            (
                NodeKind::File,
                Some(nu + m as usize),
                format!("f{f}.rs"),
                format!("u{u}/m{m}/f{f}.rs"),
                Subkind(if test {
                    FileKind::Test as u16
                } else {
                    FileKind::Source as u16
                }),
                if test {
                    NodeFlags::TEST
                } else {
                    NodeFlags::EMPTY
                },
                Lang::Rust,
            )
        };
        let row = NodeRow {
            id: ids[l],
            parent: parent.map(|p| ids[p]),
            kind,
            subkind,
            name,
            path: RepoPath::try_from(path.as_str()).expect("generated paths are valid"),
            file: None,
            start_line: 0,
            end_line: 0,
            lang,
            flags,
            content_hash: None,
        };
        let pix = parent.map_or(NONE, |p| ix_of[p]);
        g.s.push(&row, pix, NONE);
    }
    g.by_id =
        g.s.ids
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i as Ix))
            .collect();
    g.dead = vec![0; g.s.len().div_ceil(64)];
    g.rebuild_children();

    // Edges, between file indexes.
    let hubs = p.hubs.unwrap_or((files / 1000).max(1) as u32).max(1) as u64;
    let hub_files: Vec<u64> = (0..hubs.min(files))
        .map(|h| (h * files / hubs.min(files)).min(files - 1))
        .collect();
    let fix = |f: u64| ix_of[nu + nm + f as usize];
    // A test file is never a target: step back to the nearest file of its
    // module that is not a test, or none.
    let untest = |mut f: u64| {
        while is_test(f) {
            if f.is_multiple_of(fpm) {
                return None;
            }
            f -= 1;
        }
        Some(f)
    };
    let mut rng = Rng(p.seed ^ 0xa71a_5eed_0000_0001);
    let p_more = (p.avg_out_degree as u64 * 1024) / (p.avg_out_degree as u64 + 1);
    let mut edges: Vec<EdgeIx> =
        Vec::with_capacity(files as usize * (p.avg_out_degree as usize + 1));
    for f in 0..files {
        let m = module_of_file(f);
        let (m_lo, m_hi) = (m * fpm, ((m + 1) * fpm).min(files));
        let u = unit_of_module(m) as u64;
        let (u_lo, u_hi) = (u * mpu * fpm, ((u + 1) * mpu * fpm).min(files));
        let mut degree = 0;
        while degree < 64 && rng.below(1024) < p_more {
            degree += 1;
        }
        if is_test(f)
            && let Some(to) = untest(f)
        {
            edges.push(edge(fix(f), fix(to), EdgeKind::Tests, Confidence::Resolved));
        }
        for _ in 0..degree {
            let roll = rng.below(100) as u32;
            let target = if roll < p.module_share_pct {
                m_lo + rng.skewed(m_hi - m_lo)
            } else if roll < p.module_share_pct + p.unit_share_pct {
                u_lo + rng.skewed(u_hi - u_lo)
            } else if rng.below(2) == 0 {
                hub_files[rng.skewed(hub_files.len() as u64) as usize]
            } else {
                rng.below(files)
            };
            let Some(target) = untest(target).filter(|&t| t != f) else {
                continue;
            };
            let kind = match rng.below(100) {
                0..70 => EdgeKind::Imports,
                70..85 => EdgeKind::Calls,
                85..95 => EdgeKind::UsesType,
                _ => EdgeKind::Inherits,
            };
            let c = rng.below(100) as u32;
            let confidence = if c < p.possible_pct {
                Confidence::Possible
            } else if c < p.possible_pct + 12 {
                Confidence::Likely
            } else if c < p.possible_pct + 32 {
                Confidence::Exact
            } else {
                Confidence::Resolved
            };
            edges.push(edge(fix(f), fix(target), kind, confidence));
        }
    }
    edges.sort_unstable_by_key(|e| (e.src, e.dst, e.kind));
    edges.dedup_by_key(|e| (e.src, e.dst, e.kind));
    let n = g.s.len();
    let ids = &g.s.ids;
    g.out = Csr::build(n, &edges, true, |i| ids[i as usize]);
    g.inc = Csr::build(n, &edges, false, |i| ids[i as usize]);
    g
}

fn edge(src: Ix, dst: Ix, kind: EdgeKind, confidence: Confidence) -> EdgeIx {
    EdgeIx {
        src,
        dst,
        kind,
        confidence,
        count: 1,
    }
}

/// A 64-bit FNV-1a hash of everything in the graph's structure and edges, in
/// index order: for tests that pin a generator's output. Not for security.
pub fn fingerprint(g: &Graph) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut put = |v: u64| {
        for b in v.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for n in 0..g.structure_len() as Ix {
        put(g.id(n).0);
        put(g.parent(n).map_or(u64::MAX, u64::from));
        put(g.kind(n) as u64);
        put(g.flags(n).0 as u64);
        for i in g.out.row(n) {
            put(u64::from(g.out.target[i]));
            put(g.out.kind[i] as u64);
            put(g.out.confidence[i] as u64);
            put(u64::from(g.out.count[i]));
        }
        put(u64::MAX - 1);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_same_graph_and_pinned_hash() {
        let a = synth_graph(1000, 1);
        let b = synth_graph(1000, 1);
        assert_eq!(a, b);
        assert_eq!(fingerprint(&a), fingerprint(&b));
        assert_ne!(fingerprint(&a), fingerprint(&synth_graph(1000, 2)));
        assert_eq!(fingerprint(&a), PINNED_SEED1_1000, "the generator changed");
    }

    // Pinned from the first run; a deliberate generator change updates it.
    const PINNED_SEED1_1000: u64 = 15443219574037656362;

    #[test]
    fn shape_is_consistent() {
        let g = synth_graph(5000, 7);
        let files = g.nodes().filter(|&n| g.kind(n) == NodeKind::File).count();
        assert_eq!(files, 5000);
        assert!(g.roots().all(|r| g.kind(r) == NodeKind::Unit));
        assert!(g.out.len() == g.inc.len() && g.out.len() > 5000 * 3);
        // Heavy tail: the busiest file has far more dependants than average.
        let max_in = g.nodes().map(|n| g.inc.row(n).len()).max().unwrap();
        let avg = g.inc.len() / files;
        assert!(max_in > avg * 10, "max {max_in}, average {avg}");
        // Test files have no dependants through dependency edges.
        for n in g.nodes() {
            if g.flags(n).contains(NodeFlags::TEST) {
                assert!(g.inc.row(n).all(|i| !g.inc.kind[i].is_dependency()));
            }
        }
        // Possible edges exist.
        assert!(g.out.confidence.contains(&Confidence::Possible));
    }

    #[test]
    fn degenerate_parameters_keep_tests_as_leaves() {
        for (fpm, every) in [(1, 10), (25, 1), (3, 2)] {
            let mut p = SynthParams::new(500, 1);
            p.files_per_module = fpm;
            p.test_every = every;
            let g = synth_with(&p);
            for n in g.nodes() {
                if g.flags(n).contains(NodeFlags::TEST) {
                    assert!(g.inc.row(n).all(|i| !g.inc.kind[i].is_dependency()));
                }
            }
        }
    }

    #[test]
    fn tiny_sizes_work() {
        for n in [1, 2, 25, 26, 801] {
            let g = synth_graph(n, 1);
            assert_eq!(
                g.nodes().filter(|&x| g.kind(x) == NodeKind::File).count(),
                n as usize
            );
        }
    }
}
