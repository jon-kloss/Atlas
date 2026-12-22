//! A derived flow (SDD 7.1, 7.3) is always a possible path, even when
//! every call on it is Exact. Only symbol Calls supply steps. The file
//! projection used by the other path queries would lose that distinction.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use atlas_core::{AtlasError, Confidence, NodeId, NodeKind, Result};

use crate::Store;
use crate::calls::{Calls, MAX_CALL_ROWS};

pub const MAX_STEPS: usize = 40;

/// Inputs for one consistent graph revision. Supply the files from
/// [`super::fan::hubs`] as stable IDs and any adapter logging marks.
/// The caller owns the revision and must change it when the facts change.
#[derive(Debug)]
pub struct FlowQuery {
    pub revision: u64,
    pub min_confidence: Confidence,
    pub hub_files: HashSet<NodeId>,
    pub logging: HashSet<NodeId>,
    /// Known body lengths in lines, excluding the signature. The store
    /// has only the whole definition, which can prove a body is short
    /// but cannot rule it out when the signature spans several lines.
    pub body_lines: HashMap<NodeId, u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    NoCandidate,
    Dock,
    Repeated,
    StepLimit,
    /// The call-site read for this symbol was capped. Do not pick a
    /// winner using an incomplete list or an incomplete subtree count.
    Truncated(NodeId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Logging,
    ShortLocal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub node: NodeId,
    /// All supporting sites, including folds, repeated invocations and
    /// alternatives at a single coordinate. Look up each target by its
    /// candidate ID. None at an unvisited terminal (dock, repeat or cap).
    pub calls: Option<Arc<Calls>>,
    pub folded: Vec<(NodeId, Fold)>,
    pub next: Option<NodeId>,
    /// One reference per other callee in source order, including hubs.
    pub branches: Vec<NodeId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedFlow {
    pub revision: u64,
    pub min_confidence: Confidence,
    pub steps: Vec<Step>,
    pub stop: Stop,
    // Preserve the prefix for cycle detection across nested expansions.
    ancestors: Vec<NodeId>,
}

impl FlowQuery {
    pub fn new(revision: u64) -> Self {
        Self {
            revision,
            min_confidence: Confidence::Likely,
            hub_files: HashSet::new(),
            logging: HashSet::new(),
            body_lines: HashMap::new(),
        }
    }

    pub fn derive(&self, store: &Store, root: NodeId) -> Result<DerivedFlow> {
        let mut walk = Walk::new(self, store);
        if walk.node(root)?.kind != NodeKind::Symbol {
            return Err(AtlasError::Invalid(format!("expected symbol {root}")));
        }
        walk.spine(root, Vec::new())
    }

    /// Derive just the selected branch. The incoming call belongs to
    /// `parent.steps[step]`. The 40-step budget includes the shared prefix.
    pub fn expand(
        &self,
        store: &Store,
        parent: &DerivedFlow,
        step: usize,
        target: NodeId,
    ) -> Result<DerivedFlow> {
        if self.revision != parent.revision || self.min_confidence != parent.min_confidence {
            return Err(AtlasError::Invalid("stale flow".into()));
        }
        let Some(fork) = parent.steps.get(step) else {
            return Err(AtlasError::Invalid("missing flow step".into()));
        };
        if !fork.branches.contains(&target) {
            return Err(AtlasError::Invalid("missing flow branch".into()));
        }
        let mut ancestors = parent.ancestors.clone();
        ancestors.extend(parent.steps[..=step].iter().map(|s| s.node));
        Walk::new(self, store).spine(target, ancestors)
    }
}

#[derive(Clone, Copy)]
struct Node {
    kind: NodeKind,
    file: Option<NodeId>,
    short: bool,
}

// One request, including all its ranking walks. Each distinct node and
// each caller's evidence are read at most once. Only the spine keeps sites.
struct Walk<'a> {
    query: &'a FlowQuery,
    store: &'a Store,
    nodes: HashMap<NodeId, Node>,
    calls: HashMap<NodeId, Arc<Calls>>,
}

impl<'a> Walk<'a> {
    fn new(query: &'a FlowQuery, store: &'a Store) -> Self {
        Self {
            query,
            store,
            nodes: HashMap::new(),
            calls: HashMap::new(),
        }
    }

    fn node(&mut self, id: NodeId) -> Result<Node> {
        if let Some(&node) = self.nodes.get(&id) {
            return Ok(node);
        }
        let row = self
            .store
            .node(id)?
            .ok_or_else(|| crate::write::not_stored("flow node", id))?;
        let short = match self.query.body_lines.get(&id) {
            Some(&lines) => lines <= 5,
            None => {
                row.start_line > 0
                    && row.end_line >= row.start_line
                    && row.end_line - row.start_line < 5
            }
        };
        let node = Node {
            kind: row.kind,
            file: row.file,
            short: short && row.kind == NodeKind::Symbol,
        };
        self.nodes.insert(id, node);
        Ok(node)
    }

    fn calls(&mut self, id: NodeId) -> Result<Arc<Calls>> {
        if let Some(calls) = self.calls.get(&id) {
            return Ok(Arc::clone(calls));
        }
        let calls = self
            .store
            .calls_from(id, self.query.min_confidence, MAX_CALL_ROWS)?;
        let calls = Arc::new(calls);
        self.calls.insert(id, Arc::clone(&calls));
        Ok(calls)
    }

    fn spine(&mut self, mut id: NodeId, ancestors: Vec<NodeId>) -> Result<DerivedFlow> {
        let mut visited: HashSet<_> = ancestors.iter().copied().collect();
        let mut steps = Vec::new();
        let stop = loop {
            let mut step = Step {
                node: id,
                calls: None,
                folded: Vec::new(),
                next: None,
                branches: Vec::new(),
            };
            let stop = if !visited.insert(id) {
                Some(Stop::Repeated)
            } else if self.node(id)?.kind == NodeKind::External {
                Some(Stop::Dock)
            } else if ancestors.len() + steps.len() + 1 >= MAX_STEPS {
                Some(Stop::StepLimit)
            } else {
                self.choose(&mut step)?
            };
            let next = step.next;
            steps.push(step);
            if let Some(reason) = stop {
                break reason;
            }
            id = next.expect("a continuing spine has a next step");
        };
        Ok(DerivedFlow {
            revision: self.query.revision,
            min_confidence: self.query.min_confidence,
            steps,
            stop,
            ancestors,
        })
    }

    fn choose(&mut self, step: &mut Step) -> Result<Option<Stop>> {
        let calls = self.calls(step.node)?;
        step.calls = Some(Arc::clone(&calls));
        if calls.truncated {
            return Ok(Some(Stop::Truncated(step.node)));
        }
        let mut eligible = Vec::new();
        for id in targets_in_order(&calls) {
            let node = self.node(id)?;
            if !matches!(node.kind, NodeKind::Symbol | NodeKind::External) {
                continue;
            }
            if self.query.logging.contains(&id) {
                step.folded.push((id, Fold::Logging));
                continue;
            }
            if node.short
                && let Some(file) = node.file
            {
                let outgoing = self.calls(id)?;
                if self.local_only(&outgoing, file)? {
                    if outgoing.truncated {
                        return Ok(Some(Stop::Truncated(id)));
                    }
                    step.folded.push((id, Fold::ShortLocal));
                    continue;
                }
            }
            step.branches.push(id);
            if !node.file.is_some_and(|f| self.query.hub_files.contains(&f)) {
                eligible.push(id);
            }
        }

        // Only a real contest needs a transitive walk. Keep the first
        // maximum, so position and then stable identity break ties (Q63).
        let Some(&first) = eligible.first() else {
            return Ok(Some(Stop::NoCandidate));
        };
        let mut winner = first;
        if eligible.len() > 1 {
            let mut count = 0;
            let mut seen = HashSet::new();
            for id in eligible {
                seen.clear();
                if let Some(cut) = self.reachable(id, &mut seen)? {
                    return Ok(Some(Stop::Truncated(cut)));
                }
                if seen.len() > count {
                    winner = id;
                    count = seen.len();
                }
            }
        }
        step.next = Some(winner);
        step.branches.retain(|&id| id != winner);
        Ok(None)
    }

    fn local_only(&mut self, calls: &Calls, file: NodeId) -> Result<bool> {
        for target in targets(calls) {
            if self.node(target)?.file != Some(file) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    // Count distinct symbols in the candidate's own call tree, including
    // its root. Docks contribute zero. A diamond or a cycle visits each
    // symbol once, regardless of the number of paths leading to it.
    fn reachable(&mut self, root: NodeId, seen: &mut HashSet<NodeId>) -> Result<Option<NodeId>> {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if self.node(id)?.kind != NodeKind::Symbol || !seen.insert(id) {
                continue;
            }
            let calls = self.calls(id)?;
            if calls.truncated {
                return Ok(Some(id));
            }
            stack.extend(targets(&calls));
        }
        Ok(None)
    }
}

fn targets(calls: &Calls) -> impl Iterator<Item = NodeId> + '_ {
    calls
        .ordered
        .iter()
        .chain(&calls.unordered)
        .flat_map(|site| site.candidates.iter().map(|c| c.dst))
}

// Order callee references only. Keep the original grouped and unsequenced
// evidence intact. Missing coordinates sort after known ones at that level.
fn targets_in_order(calls: &Calls) -> impl Iterator<Item = NodeId> {
    let mut keys = Vec::new();
    for site in calls.ordered.iter().chain(&calls.unordered) {
        for c in &site.candidates {
            keys.push((
                site.line.is_none(),
                site.line,
                site.column.is_none(),
                site.column,
                c.dst,
            ));
        }
    }
    keys.sort_unstable();
    let mut seen = HashSet::new();
    keys.into_iter()
        .map(|(.., dst)| dst)
        .filter(move |id| seen.insert(*id))
}
