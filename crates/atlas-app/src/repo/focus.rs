//! The focus on the repository thread (#536): which selection to focus on,
//! the focus last built and what it was built from, and which of the
//! focus and the page's own set (search, a tool) the map lights.
//!
//! Two writers light the map: the page (`set_highlight`, #348) and the
//! focus. They are kept apart, so neither clears the other: the one set
//! last is lit, and when it ends the other one, if any, is lit again.
//! Clearing a search's kept set leaves the focus lit, and a new selection
//! lights over a kept set until the selection is cleared.

use std::sync::Arc;
use std::time::Instant;

use atlas_core::NodeId;
use atlas_graph::Graph;
use atlas_scene::from_graph::OwnedSceneInput;
use atlas_scene::ribbons::Ribbon;

use crate::session::HighlightAsk;
use crate::session::focus_links::{self, FocusAsk, FocusBuilt};

/// What the main thread is told: the focus is lit, with these ribbons.
#[derive(Clone, Debug, PartialEq)]
pub struct FocusShown {
    pub ribbons: Arc<[Ribbon]>,
    pub lit: atlas_api::FocusLit,
}

/// What a built focus was built from: the ask, the graph whose edges it
/// read and the city it was laid on.
#[derive(Clone)]
struct Basis {
    seq: u64,
    edges: Arc<Graph>,
    input: Arc<OwnedSceneInput>,
}

impl PartialEq for Basis {
    fn eq(&self, o: &Basis) -> bool {
        self.seq == o.seq
            && Arc::ptr_eq(&self.edges, &o.edges)
            && Arc::ptr_eq(&self.input, &o.input)
    }
}

/// The focus state of the driver.
#[derive(Default)]
pub(super) struct FocusState {
    ask: Option<FocusAsk>,
    /// Counts asks, so a late symbol answer for an older one is dropped.
    seq: u64,
    /// When the ask arrived, for the timing line; taken once reported.
    asked_at: Option<Instant>,
    basis: Option<Basis>,
    built: Option<FocusBuilt>,
    /// Order stamps of the last focus ask and the last page set: the
    /// newer one is lit.
    focus_order: u64,
    page_order: u64,
    orders: u64,
    /// The page's own set (#348).
    page: Option<HighlightAsk>,
    /// [`FocusState::built`] as a highlight request.
    lit_ask: Option<HighlightAsk>,
    /// What the main thread was last told is lit; `None`: nothing.
    sent: Option<FocusShown>,
    /// The time from the ask to the first build, for the timing line.
    build_ms: f64,
    /// The live index's graph last given, the graph shown, and whether
    /// they have the same nodes (compared once per pair).
    edges: Option<(Arc<Graph>, Arc<Graph>, bool)>,
}

/// What the driver must do after [`FocusState::refresh`].
pub(super) struct Refresh {
    /// Read the symbol's own connections from the index on a worker.
    pub symbol: Option<(u64, FocusAsk)>,
}

impl FocusState {
    fn stamp(&mut self) -> u64 {
        self.orders += 1;
        self.orders
    }

    /// The graph whose connections a focus reads: the live index's, when it
    /// has the same nodes as `shown` (its indexes are the city's), else
    /// `shown` (a structural change on its way).
    pub fn edges_for(&mut self, live: Option<Arc<Graph>>, shown: &Arc<Graph>) -> Arc<Graph> {
        let Some(live) = live else {
            self.edges = None;
            return shown.clone();
        };
        let same = match &self.edges {
            Some((l, s, same)) if Arc::ptr_eq(l, &live) && Arc::ptr_eq(s, shown) => *same,
            _ => Arc::ptr_eq(&live, shown) || live.structure().ids == shown.structure().ids,
        };
        self.edges = Some((live.clone(), shown.clone(), same));
        if same { live } else { shown.clone() }
    }

    /// A new selection, or none. The same ask again changes nothing.
    pub fn ask(&mut self, ask: Option<FocusAsk>) {
        if ask == self.ask {
            return;
        }
        // Only a new node is a new focus: the Possible toggle changes what
        // it lights, not whether it is newer than a tool's set.
        if ask.map(|a| a.node) != self.ask.map(|a| a.node) {
            self.focus_order = self.stamp();
        }
        self.ask = ask;
        self.seq += 1;
        self.asked_at = ask.map(|_| Instant::now());
        self.basis = None;
        self.set_built(None);
    }

    /// Keeps the focus built and its highlight, made once per focus so the
    /// driver's every-pass compare is a pointer compare.
    fn set_built(&mut self, built: Option<FocusBuilt>) {
        self.lit_ask = built.as_ref().map(|f| HighlightAsk {
            label: f.label.clone(),
            nodes: f.files.clone().into(),
            tiers: None,
        });
        self.built = built;
    }

    /// The page set a highlight, or cleared its own.
    pub fn page(&mut self, ask: Option<HighlightAsk>) {
        self.page = ask;
        self.page_order = self.stamp();
    }

    /// Builds the focus again when the ask, the edges or the city changed.
    /// `edges` is the graph with the current connections and the same
    /// nodes as `shown` (or `shown` itself); `shown` holds the symbols.
    /// With `ready` false (no connections yet) nothing is lit.
    pub fn refresh(
        &mut self,
        shown: Option<(&Arc<Graph>, &Arc<Graph>, &Arc<OwnedSceneInput>)>,
        ready: bool,
    ) -> Refresh {
        let mut out = Refresh { symbol: None };
        let (Some(ask), Some((edges, graph, input)), true) = (self.ask, shown, ready) else {
            self.basis = None;
            if self.built.is_some() {
                self.set_built(None);
            }
            return out;
        };
        let basis = Basis {
            seq: self.seq,
            edges: edges.clone(),
            input: input.clone(),
        };
        if self.basis.as_ref() == Some(&basis) {
            return out;
        }
        let first = self.basis.as_ref().is_none_or(|b| b.seq != self.seq);
        self.basis = Some(basis);
        let t = Instant::now();
        // A symbol: its file stands in at once; its own connections follow
        // from the index.
        let symbol = focus_links::is_symbol(graph, ask.node);
        // A symbol's own focus stays lit while it is read again for the new
        // connections or city: no flicker back to its file on every save.
        if symbol && !first && self.built.as_ref().is_some_and(|f| f.lit.symbol) {
            out.symbol = Some((self.seq, ask));
            return out;
        }
        let file_ask = if symbol {
            let ix = graph.ix(ask.node).and_then(|ix| graph.file(ix));
            match ix {
                Some(f) => FocusAsk {
                    node: graph.id(f),
                    ..ask
                },
                None => ask,
            }
        } else {
            ask
        };
        let built = focus_links::build(edges, input, file_ask).map(|mut f| {
            f.lit.node = ask.node.into();
            if symbol {
                f.label = graph
                    .ix(ask.node)
                    .map(|ix| graph.name(ix).to_owned())
                    .unwrap_or_default();
            }
            f
        });
        self.set_built(built);
        if first {
            self.build_ms = t.elapsed().as_secs_f64() * 1e3;
        }
        if symbol && self.built.is_some() {
            out.symbol = Some((self.seq, ask));
        }
        out
    }

    /// A symbol's own focus arrived for ask `seq`: it replaces the file's,
    /// unless the ask or the city changed meanwhile.
    pub fn symbol_built(
        &mut self,
        seq: u64,
        built: Option<FocusBuilt>,
        input: &Arc<OwnedSceneInput>,
    ) {
        let current = self
            .basis
            .as_ref()
            .is_some_and(|b| b.seq == seq && Arc::ptr_eq(&b.input, input));
        if current && let Some(b) = built {
            self.set_built(Some(b));
        }
    }

    /// The focus is what the map lights: it was asked after the page's set,
    /// or the page has none.
    fn focus_lit(&self) -> bool {
        self.built.is_some() && (self.page.is_none() || self.focus_order > self.page_order)
    }

    /// The set the map should light now.
    pub fn highlight(&self) -> Option<HighlightAsk> {
        if self.focus_lit() {
            return self.lit_ask.clone();
        }
        self.page.clone()
    }

    /// What to tell the main thread, when it changed: `Some(None)` ends
    /// the focus on the map.
    pub fn take_update(&mut self) -> Option<Option<FocusShown>> {
        let now = if self.focus_lit() {
            self.built.as_ref().map(|f| FocusShown {
                ribbons: f.ribbons.clone(),
                lit: f.lit.clone(),
            })
        } else {
            None
        };
        if now == self.sent {
            return None;
        }
        self.sent.clone_from(&now);
        Some(now)
    }

    /// The timing line of a new focus, once it is lit: from the ask
    /// reaching this thread to its ribbons and highlight being sent.
    pub fn take_timing(&mut self) -> Option<String> {
        let f = self.built.as_ref()?;
        if !self.focus_lit() {
            return None;
        }
        let at = self.asked_at.take()?;
        Some(format!(
            "atlas focus: files={} uses={} used_by={} ribbons={} grouped={} build_ms={:.2} to_lit_ms={:.2}",
            f.files.len(),
            f.lit.uses,
            f.lit.used_by,
            f.ribbons.len(),
            f.lit.grouped,
            self.build_ms,
            at.elapsed().as_secs_f64() * 1e3,
        ))
    }

    /// The node in focus.
    #[must_use]
    pub fn node(&self) -> Option<NodeId> {
        self.ask.map(|a| a.node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(label: &str) -> HighlightAsk {
        HighlightAsk {
            label: label.into(),
            nodes: Arc::from(vec![NodeId(1)]),
            tiers: None,
        }
    }

    fn city() -> (Arc<Graph>, Arc<OwnedSceneInput>, NodeId) {
        let graph = atlas_graph::synth::synth_graph(500, 3);
        let mut fs = Vec::new();
        for ix in graph.nodes() {
            if graph.kind(ix) == atlas_core::NodeKind::File {
                fs.push(atlas_layout::model::FileIn {
                    id: graph.id(ix),
                    measure: atlas_layout::model::Measure::Lines(100),
                    first_commit: 0,
                    path: graph.path(ix).to_vec(),
                });
            }
        }
        let plan = atlas_layout::plan_tree_named(
            &fs,
            &[],
            &atlas_layout::districts::Grouping::default(),
            "repository",
        );
        let layout = atlas_layout::survey(&plan.tree);
        let input = atlas_scene::from_graph::scene_input(&graph, &layout);
        let file = input
            .graph_ix
            .iter()
            .copied()
            .find(|&ix| graph.out.row(ix).len() + graph.inc.row(ix).len() > 0)
            .map(|ix| graph.id(ix))
            .unwrap();
        (Arc::new(graph), Arc::new(input), file)
    }

    fn ask(node: NodeId) -> FocusAsk {
        FocusAsk {
            node,
            include_possible: false,
        }
    }

    #[test]
    fn the_newer_of_the_focus_and_the_page_set_is_lit() {
        let (g, input, file) = city();
        let mut f = FocusState::default();
        f.page(Some(page("Search: db")));
        assert_eq!(f.highlight(), Some(page("Search: db")));
        // A selection: the focus lights over the kept set.
        f.ask(Some(ask(file)));
        f.refresh(Some((&g, &g, &input)), true);
        let lit = f.highlight().unwrap();
        assert!(lit.nodes.contains(&file));
        let shown = f.take_update().expect("the focus is shown").unwrap();
        assert_eq!(shown.lit.node, file.into());
        assert!(f.take_update().is_none(), "sent once");
        assert!(f.take_timing().unwrap().starts_with("atlas focus: files="));
        assert!(f.take_timing().is_none(), "reported once");
        // The page clears its own set: the focus stays lit.
        f.page(None);
        assert_eq!(f.highlight(), Some(lit.clone()));
        assert!(f.take_update().is_none());
        // A tool lights a set after the selection: the tool's is lit and
        // the focus leaves the map.
        f.page(Some(page("Blast radius")));
        assert_eq!(f.highlight(), Some(page("Blast radius")));
        assert_eq!(f.take_update(), Some(None));
        // The Possible toggle is not a new focus: the tool's set stays lit.
        f.ask(Some(FocusAsk {
            node: file,
            include_possible: true,
        }));
        f.refresh(Some((&g, &g, &input)), true);
        assert_eq!(f.highlight(), Some(page("Blast radius")));
        assert!(f.take_update().is_none());
        // Esc: the selection goes; the tool's set stays.
        f.ask(None);
        f.refresh(Some((&g, &g, &input)), true);
        assert_eq!(f.highlight(), Some(page("Blast radius")));
        assert!(f.take_update().is_none());
    }

    #[test]
    fn nothing_is_lit_before_the_connections_are_found() {
        let (g, input, file) = city();
        let mut f = FocusState::default();
        f.ask(Some(ask(file)));
        f.refresh(Some((&g, &g, &input)), false);
        assert_eq!(f.highlight(), None);
        assert!(f.take_update().is_none());
        // Found: lit.
        f.refresh(Some((&g, &g, &input)), true);
        assert!(f.highlight().is_some());
        assert!(f.take_update().unwrap().is_some());
        // The same ask again changes nothing; a new graph builds again.
        f.ask(Some(ask(file)));
        assert!(f.highlight().is_some());
        let g2 = Arc::new((*g).clone());
        f.refresh(Some((&g2, &g2, &input)), true);
        assert!(f.take_update().is_none(), "built again, the same ribbons");
        // Cleared.
        f.ask(None);
        f.refresh(Some((&g2, &g2, &input)), true);
        assert_eq!(f.take_update(), Some(None));
        assert_eq!(f.node(), None);
    }

    #[test]
    fn a_late_symbol_focus_for_an_older_ask_is_dropped() {
        let (g, input, file) = city();
        let mut f = FocusState::default();
        f.ask(Some(ask(file)));
        f.refresh(Some((&g, &g, &input)), true);
        let mine = f.built.clone().unwrap();
        let mut other = mine.clone();
        other.lit.symbol = true;
        // An answer for an older ask: dropped.
        f.symbol_built(f.seq - 1, Some(other.clone()), &input);
        assert_eq!(f.built.as_ref(), Some(&mine));
        f.symbol_built(f.seq, Some(other.clone()), &input);
        assert_eq!(f.built.as_ref(), Some(&other));
        assert_eq!(f.highlight().unwrap().nodes[..], other.files[..]);
    }
}
