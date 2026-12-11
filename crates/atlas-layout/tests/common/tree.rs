//! A seeded, repository-shaped container tree for the live layout tests and
//! the `live_change` example. Shared by path so the two stay identical.

#![allow(dead_code)]

use atlas_core::NodeId;
use atlas_layout::{ContainerIn, ContainerKind, FileIn, Measure, Role};

/// SplitMix64.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// Container ids are small numbers, file ids start here.
pub const FIRST_FILE_ID: u64 = 1 << 32;

/// A line count spread over every bucket, mostly small.
pub fn lines(rng: &mut Rng) -> u32 {
    match rng.below(10) {
        0..=4 => 1 + rng.below(25) as u32,
        5..=6 => 26 + rng.below(75) as u32,
        7..=8 => 101 + rng.below(300) as u32,
        _ => 401 + rng.below(3000) as u32,
    }
}

pub fn container(id: u64, kind: ContainerKind, path: String) -> ContainerIn {
    ContainerIn {
        id: NodeId(id),
        kind,
        role: Role::Library,
        pinned_order: None,
        first_commit: 0,
        path: path.into_bytes(),
        children: Vec::new(),
        files: Vec::new(),
    }
}

/// City > `districts` districts > `modules` modules each > `files` files
/// each (on average; each module gets 1 to 2 * files - 1). Commit times have
/// ties so path order matters too.
pub fn tree(districts: u32, modules: u32, files: u32, seed: u64) -> ContainerIn {
    let mut rng = Rng(seed);
    let mut next_id = 2u64;
    let mut file_id = FIRST_FILE_ID;
    let mut city = container(1, ContainerKind::City, String::new());
    for d in 0..districts {
        let mut dist = container(next_id, ContainerKind::District, format!("d{d}"));
        next_id += 1;
        for m in 0..modules {
            let mut module = container(next_id, ContainerKind::Module, format!("d{d}/m{m}"));
            next_id += 1;
            let n = 1 + rng.below(u64::from(2 * files - 1)) as u32;
            for f in 0..n {
                module.files.push(FileIn {
                    id: NodeId(file_id),
                    measure: Measure::Lines(lines(&mut rng)),
                    first_commit: rng.below(50) as i64,
                    path: format!("d{d}/m{m}/f{f}").into_bytes(),
                });
                file_id += 1;
            }
            dist.children.push(module);
        }
        city.children.push(dist);
    }
    city
}
