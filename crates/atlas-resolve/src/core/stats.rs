//! Counts of what the resolver did, per language and reference kind.

use std::collections::BTreeMap;
use std::fmt;

use atlas_core::{Confidence, Lang, RefKind};

/// Counts for the references of one (language, kind).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefCounts {
    /// References read.
    pub seen: u64,
    /// References that gave at least one edge, by the confidence of the
    /// step that answered (`Possible`, `Likely`, `Resolved`, `Exact`).
    pub by_confidence: [u64; 4],
    /// No definition found.
    pub unresolved: u64,
    /// More candidates than the cap: none recorded (open question Q30).
    pub capped: u64,
    /// The language resolver said the name leaves the repository.
    pub outside: u64,
    /// Resolved only to the enclosing symbol itself (recursion): no edge.
    pub self_refs: u64,
}

impl RefCounts {
    /// References resolved at `c`.
    pub fn at(&self, c: Confidence) -> u64 {
        self.by_confidence[c.value() as usize]
    }

    /// References that gave at least one edge.
    pub fn resolved(&self) -> u64 {
        self.by_confidence.iter().sum()
    }

    fn add(&mut self, o: &RefCounts) {
        self.seen += o.seen;
        for (a, b) in self.by_confidence.iter_mut().zip(o.by_confidence) {
            *a += b;
        }
        self.unresolved += o.unresolved;
        self.capped += o.capped;
        self.outside += o.outside;
        self.self_refs += o.self_refs;
    }
}

/// Counts for the imports of one language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportCounts {
    /// Import records read.
    pub seen: u64,
    /// `Imports` edges made (one import can reach several files).
    pub edges: u64,
    /// Imports that leave the repository (open question Q9).
    pub outside: u64,
    /// Imports not followed: counted by the language resolver, or every
    /// import of a file with none.
    pub unresolved: u64,
    /// Imports of assets (a stylesheet, an image): no edge (a `Loads` edge
    /// in SDD 6.1, not made yet).
    pub assets: u64,
}

impl ImportCounts {
    fn add(&mut self, o: &ImportCounts) {
        self.seen += o.seen;
        self.edges += o.edges;
        self.outside += o.outside;
        self.unresolved += o.unresolved;
        self.assets += o.assets;
    }
}

/// What a run (or one file) resolved, by language and kind. Ordered maps,
/// so the same run prints the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolveStats {
    pub refs: BTreeMap<(Lang, RefKind), RefCounts>,
    pub imports: BTreeMap<Lang, ImportCounts>,
}

impl ResolveStats {
    /// Add `o` into `self`.
    pub fn merge(&mut self, o: &ResolveStats) {
        for (k, v) in &o.refs {
            self.refs.entry(*k).or_default().add(v);
        }
        for (k, v) in &o.imports {
            self.imports.entry(*k).or_default().add(v);
        }
    }

    /// The reference counts summed over languages and kinds.
    pub fn ref_totals(&self) -> RefCounts {
        let mut t = RefCounts::default();
        self.refs.values().for_each(|v| t.add(v));
        t
    }

    /// The reference counts of one kind, summed over languages.
    pub fn kind_totals(&self, kind: RefKind) -> RefCounts {
        let mut t = RefCounts::default();
        self.refs
            .iter()
            .filter(|((_, k), _)| *k == kind)
            .for_each(|(_, v)| t.add(v));
        t
    }

    /// The import counts summed over languages.
    pub fn import_totals(&self) -> ImportCounts {
        let mut t = ImportCounts::default();
        self.imports.values().for_each(|v| t.add(v));
        t
    }
}

fn name(v: impl fmt::Debug) -> String {
    format!("{v:?}").to_lowercase()
}

impl fmt::Display for ResolveStats {
    /// One line per (language, kind) and per language for imports.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for ((lang, kind), c) in &self.refs {
            writeln!(
                f,
                "refs {} {}: seen={} resolved={} likely={} possible={} unresolved={} capped={} outside={} self={}",
                name(lang),
                name(kind),
                c.seen,
                c.at(Confidence::Resolved) + c.at(Confidence::Exact),
                c.at(Confidence::Likely),
                c.at(Confidence::Possible),
                c.unresolved,
                c.capped,
                c.outside,
                c.self_refs
            )?;
        }
        for (lang, c) in &self.imports {
            write!(
                f,
                "imports {}: seen={} edges={} outside={} unresolved={}",
                name(lang),
                c.seen,
                c.edges,
                c.outside,
                c.unresolved
            )?;
            // Only languages with asset imports print the count.
            if c.assets > 0 {
                write!(f, " assets={}", c.assets)?;
            }
            writeln!(f)?;
        }
        Ok(())
    }
}
