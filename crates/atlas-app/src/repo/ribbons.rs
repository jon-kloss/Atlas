//! Highways on the map (#454, SDD 6.3, 17.3): the `atlas-ribbons` thread.
//!
//! The scene worker runs on the `atlas-repo` thread, between saves; a
//! ribbon view at 1,000,000 files takes a few hundred milliseconds and the
//! table about a second, so neither runs there. This thread holds the
//! [`RibbonTable`] of the city on screen and builds a [`RibbonSet`] view
//! only when the table or the zoom level's [`Grain`] changes, never per
//! frame. The buildings never wait for it: what it sends goes out on the
//! same channel after the scene batch it belongs to was already queued.
//!
//! - [`RibbonMsg::Source`]: a new city (the index shown, or a live run that
//!   moved plots or changed the structure). The table is built again from
//!   that graph's file-grain edges.
//! - [`RibbonMsg::Edges`]: the connections changed (#422). When the new
//!   graph has the same nodes as the table's, the out-rows of every
//!   building are compared and the table is patched with the rows that
//!   differ ([`RibbonTable::apply`]). The live index's change events name
//!   files, but a snapshot can already hold changes whose events are still
//!   on their way, so the rows themselves are compared, not the names. A
//!   graph with other nodes is a structural change: its live run sends a
//!   new source, taken later, which holds these edges too.
//! - [`RibbonMsg::Grain`]: the zoom level changed. Systems shows highways
//!   between districts, Modules between modules, closer levels nothing
//!   (open point B of the M2 interface plan; a focus, story 10, lights
//!   exact connections there). Views are kept per grain until the table
//!   changes, so stepping between two levels costs nothing.
//!
//! Messages waiting are merged before any work (the last source wins, the
//! last edges after it, the last grain), so a burst of saves or zoom steps
//! costs one table patch and one view.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Instant;

use atlas_graph::Graph;
use atlas_scene::from_graph::{OwnedSceneInput, hubs_of};
use atlas_scene::ribbons::graph::{edges_of, table_from_graph};
use atlas_scene::ribbons::{Grain, Ribbon, RibbonSet, RibbonTable, ViewParams};

use super::{RepoUpdate, Waker};

/// A message to the ribbon thread.
pub enum RibbonMsg {
    /// A new city: `input` was made from `graph`. The table is built again.
    Source {
        graph: Arc<Graph>,
        input: Arc<OwnedSceneInput>,
    },
    /// The live index's graph now: its connections may have changed.
    Edges(Arc<Graph>),
    /// The grain of the zoom level, `None` at Files and closer.
    Grain(Option<Grain>),
}

/// The highways to draw, for the main thread.
#[derive(Clone, Debug)]
pub struct RibbonsShown {
    /// Strongest first, at most 150; empty clears the map's highways.
    pub ribbons: Arc<[Ribbon]>,
    /// The grain they were built at; `None` when there are none to show.
    pub grain: Option<Grain>,
}

/// What a step did, for the timing line and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepTiming {
    /// The table was built again, and how long it took.
    pub table_ms: Option<f64>,
    /// The table was patched: buildings whose rows changed, and the time.
    pub patched: Option<(u64, f64)>,
    /// A view was built, and how long it took.
    pub view_ms: Option<f64>,
}

/// The table, the views and what was last sent. Pure: the thread feeds it
/// merged messages and sends what [`Highways::output`] returns.
#[derive(Default)]
pub struct Highways {
    /// The graph whose edges the table holds, the input of the city, and
    /// the table. The graph has the same nodes as the input's graph.
    basis: Option<(Arc<Graph>, Arc<OwnedSceneInput>, RibbonTable)>,
    grain: Option<Grain>,
    /// Views of the table, district grain first.
    views: [Option<Arc<[Ribbon]>>; 2],
    /// What the main thread holds.
    sent: Option<Arc<[Ribbon]>>,
}

fn slot(g: Grain) -> usize {
    match g {
        Grain::District => 0,
        Grain::Module => 1,
    }
}

/// Whether two graphs have the same structure nodes at the same indexes.
fn same_nodes(a: &Graph, b: &Graph) -> bool {
    std::ptr::eq(a, b) || a.structure().ids == b.structure().ids
}

/// Whether the out-row of `ix` is the same in both graphs (same nodes).
fn same_row(a: &Graph, b: &Graph, ix: atlas_graph::Ix) -> bool {
    let (ra, rb) = (a.out.row(ix), b.out.row(ix));
    ra.len() == rb.len()
        && a.out.target[ra.clone()] == b.out.target[rb.clone()]
        && a.out.kind[ra.clone()] == b.out.kind[rb.clone()]
        && a.out.confidence[ra.clone()] == b.out.confidence[rb.clone()]
        && a.out.count[ra] == b.out.count[rb]
}

impl Highways {
    /// Takes the messages that waited, merged.
    pub fn take(&mut self, msgs: Vec<RibbonMsg>) -> StepTiming {
        let mut source = None;
        let mut edges = None;
        for m in msgs {
            match m {
                RibbonMsg::Source { graph, input } => {
                    source = Some((graph, input));
                    edges = None;
                }
                RibbonMsg::Edges(g) => edges = Some(g),
                RibbonMsg::Grain(g) => self.grain = g,
            }
        }
        let mut timing = StepTiming::default();
        if let Some((graph, input)) = source {
            let t = Instant::now();
            let table = table_from_graph(&graph, &input, &hubs_of(&graph, &input));
            timing.table_ms = Some(ms(t));
            self.basis = Some((graph, input, table));
            self.views = [None, None];
        }
        if let Some(g) = edges {
            self.edges(g, &mut timing);
        }
        timing
    }

    /// Patches the table to the edges of `graph`.
    fn edges(&mut self, graph: Arc<Graph>, timing: &mut StepTiming) {
        let Some((old, input, table)) = self.basis.as_mut() else {
            return;
        };
        // Other nodes: a structural change, whose live run sends the new
        // source (taken later, so it holds these edges too).
        if Arc::ptr_eq(old, &graph) || !same_nodes(old, &graph) {
            return;
        }
        let t = Instant::now();
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut changed = 0u64;
        for &ix in &input.graph_ix {
            if same_row(old, &graph, ix) {
                continue;
            }
            changed += 1;
            before.extend(edges_of(old, input, ix));
            after.extend(edges_of(&graph, input, ix));
        }
        if changed > 0 {
            let city = &input.source.city;
            // The hub set may have changed with the measures: the table
            // holds it, so a different set means a fresh table.
            let mut hubs: Vec<u32> = hubs_of(&graph, input)
                .iter()
                .filter_map(|&h| input.building_of(h))
                .collect();
            hubs.sort_unstable();
            hubs.dedup();
            if table.apply(city, &before, &after).is_err() || hubs != table.hubs() {
                // Never expected: the table holds what `old` holds. A fresh
                // build is always right.
                *table = table_from_graph(&graph, input, &hubs_of(&graph, input));
            }
            self.views = [None, None];
        }
        *old = graph;
        timing.patched = Some((changed, ms(t)));
    }

    /// What the main thread should hold now, when it differs from what it
    /// holds; builds the view if needed.
    pub fn output(&mut self, timing: &mut StepTiming) -> Option<RibbonsShown> {
        let want = self.want(timing);
        self.offer(want)
    }

    /// The highways to show now; builds the view if it is not kept.
    fn want(&mut self, timing: &mut StepTiming) -> Arc<[Ribbon]> {
        match (self.grain, &self.basis) {
            (Some(g), Some((_, input, table))) => {
                let view = &mut self.views[slot(g)];
                match view {
                    Some(v) => v.clone(),
                    None => {
                        let t = Instant::now();
                        let set: RibbonSet = table.view(
                            &input.source.city,
                            &ViewParams {
                                grain: g,
                                // Hub edges show on a click, as a focus (SDD 6.3).
                                leave_out_hubs: true,
                                ..ViewParams::default()
                            },
                        );
                        timing.view_ms = sum(timing.view_ms, Some(ms(t)));
                        let v: Arc<[Ribbon]> = set.ribbons.into();
                        *view = Some(v.clone());
                        v
                    }
                }
            }
            _ => Arc::from(Vec::new()),
        }
    }

    /// `want` as an update for the main thread, when it differs from what
    /// the main thread holds (which it then is).
    fn offer(&mut self, want: Arc<[Ribbon]>) -> Option<RibbonsShown> {
        // At most 150 records: compared whole, so a patch that changes no
        // highway (an edge inside a module) sends nothing.
        let same = match &self.sent {
            Some(s) => Arc::ptr_eq(s, &want) || s[..] == want[..],
            None => want.is_empty(),
        };
        if same {
            return None;
        }
        self.sent = Some(want.clone());
        let grain = (!want.is_empty()).then_some(self.grain).flatten();
        Some(RibbonsShown {
            ribbons: want,
            grain,
        })
    }

    /// How many highways the main thread holds.
    fn sent_len(&self) -> usize {
        self.sent.as_ref().map_or(0, |s| s.len())
    }

    /// The table's rows and totals, for tests.
    #[must_use]
    pub fn table(&self) -> Option<&RibbonTable> {
        self.basis.as_ref().map(|(_, _, t)| t)
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// The messages waiting on `rx`: `Err` when every sender is gone.
fn waiting(rx: &Receiver<RibbonMsg>) -> Result<Vec<RibbonMsg>, ()> {
    let mut msgs = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(m) => msgs.push(m),
            Err(TryRecvError::Empty) => return Ok(msgs),
            Err(TryRecvError::Disconnected) => return Err(()),
        }
    }
}

impl Highways {
    /// One step of the thread: takes `msgs`, builds what to show, then asks
    /// `more` for messages that came meanwhile. If there are any, the view
    /// just built is stale (an older table or grain): it is never sent, and
    /// the new messages are taken in turn. Returns the update to send, the
    /// timing of the steps, and the stale views dropped; `None` for the
    /// update when the senders are gone.
    pub fn step(
        &mut self,
        mut msgs: Vec<RibbonMsg>,
        more: &mut dyn FnMut() -> Result<Vec<RibbonMsg>, ()>,
    ) -> Option<(Option<RibbonsShown>, StepTiming, u32)> {
        let mut timing = StepTiming::default();
        let mut stale = 0;
        loop {
            let t = self.take(msgs);
            timing.table_ms = sum(timing.table_ms, t.table_ms);
            timing.patched = match (timing.patched, t.patched) {
                (Some((a, x)), Some((b, y))) => Some((a + b, x + y)),
                (a, b) => a.or(b),
            };
            let want = self.want(&mut timing);
            let next = more().ok()?;
            if next.is_empty() {
                return Some((self.offer(want), timing, stale));
            }
            stale += 1;
            msgs = next;
        }
    }
}

fn sum(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + b),
        (a, b) => a.or(b),
    }
}

/// Runs the ribbon thread until every sender is gone: the driver holds the
/// only one, so the thread ends with it (a repository closed, the session
/// stopped, or the driver gone), after the step in progress.
pub fn run(rx: &Receiver<RibbonMsg>, out: &Sender<RepoUpdate>, wake: &Waker) {
    let mut h = Highways::default();
    let open = Instant::now();
    while let Ok(first) = rx.recv() {
        let Ok(mut msgs) = waiting(rx) else {
            return;
        };
        msgs.insert(0, first);
        let Some((shown, timing, _)) = h.step(msgs, &mut || waiting(rx)) else {
            return;
        };
        if let Some(text) = report(&h, &timing, ms(open)) {
            eprintln!("{text}");
        }
        if let Some(shown) = shown {
            if out.send(RepoUpdate::Ribbons(shown)).is_err() {
                return;
            }
            wake();
        }
    }
}

/// The line for a step, if it built a table or a view: also when nothing is
/// to be shown (`ribbons=0`, grain `none`), and before any grain is known.
fn report(h: &Highways, t: &StepTiming, at_ms: f64) -> Option<String> {
    if t.table_ms.is_none() && t.view_ms.is_none() {
        return None;
    }
    let held = h.sent_len();
    let grain = if held > 0 { h.grain } else { None };
    Some(line(grain, held, t, at_ms))
}

/// The timing line of a step that built something; `at_ms` is the time
/// since the thread started, to tell which update a line belongs to.
fn line(grain: Option<Grain>, ribbons: usize, t: &StepTiming, at_ms: f64) -> String {
    let grain = match grain {
        Some(Grain::District) => "district",
        Some(Grain::Module) => "module",
        None => "none",
    };
    let opt = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:.1}"));
    format!(
        "atlas highways: t_ms={at_ms:.0} grain={grain} ribbons={ribbons} table_ms={} patch_ms={} view_ms={}",
        opt(t.table_ms),
        opt(t.patched.map(|p| p.1)),
        opt(t.view_ms),
    )
}

/// Starts the ribbon thread. Returns its sender, or `None` when the thread
/// could not start (the map then has no highways; logged by the caller).
pub fn spawn(out: Sender<RepoUpdate>, wake: Waker) -> std::io::Result<Sender<RibbonMsg>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("atlas-ribbons".into())
        .spawn(move || run(&rx, &out, &wake))?;
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::{Confidence, EdgeKind, MetricKey, NodeKind};
    use atlas_graph::{EdgeDelta, FileEdge};
    use atlas_layout::districts::{Grouping, UnitRef};
    use atlas_layout::model::{FileIn, Measure};
    use atlas_scene::from_graph::scene_input;
    use atlas_scene::ribbons::MAX_RIBBONS;

    /// A synthetic graph with edges, laid out by its folders.
    fn city(files: u32) -> (Arc<Graph>, Arc<OwnedSceneInput>) {
        lay_out(atlas_graph::synth::synth_graph(files, 3))
    }

    /// `testdata/fixture-repo` indexed with links, laid out by its folders.
    fn fixture() -> (Arc<Graph>, Arc<OwnedSceneInput>) {
        use std::sync::atomic::AtomicBool;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/fixture-repo")
            .canonicalize()
            .unwrap();
        let mut store = atlas_graph::Store::in_memory().unwrap();
        let opts = atlas_index::IndexOptions {
            threads: 2,
            refs: true,
            ..atlas_index::IndexOptions::new(&root)
        };
        atlas_index::index_cold(&opts, &mut store, &|_| {}, &AtomicBool::new(false)).unwrap();
        let s = atlas_index::index_links(
            &atlas_index::LinkOptions::new(),
            &mut store,
            &|_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(s.edges > 0);
        lay_out(Graph::load(&store, atlas_graph::Load::Structure).unwrap())
    }

    fn lay_out(graph: Graph) -> (Arc<Graph>, Arc<OwnedSceneInput>) {
        let mut units = Vec::new();
        let mut fs = Vec::new();
        for ix in graph.nodes() {
            match graph.kind(ix) {
                NodeKind::Unit => units.push(UnitRef {
                    id: graph.id(ix),
                    root: graph.path(ix).to_vec(),
                    role: None,
                    name: graph.name(ix).to_owned(),
                }),
                NodeKind::File => fs.push(FileIn {
                    id: graph.id(ix),
                    measure: Measure::Lines(
                        graph.metric(MetricKey::Loc, ix).unwrap_or(100.0) as u32
                    ),
                    first_commit: 0,
                    path: graph.path(ix).to_vec(),
                }),
                _ => {}
            }
        }
        let plan = atlas_layout::plan_tree_named(&fs, &units, &Grouping::default(), "repository");
        let layout = atlas_layout::survey(&plan.tree);
        let input = scene_input(&graph, &layout);
        (Arc::new(graph), Arc::new(input))
    }

    fn view(graph: &Graph, input: &OwnedSceneInput, grain: Grain) -> Vec<Ribbon> {
        table_from_graph(graph, input, &[])
            .view(
                &input.source.city,
                &ViewParams {
                    grain,
                    ..ViewParams::default()
                },
            )
            .ribbons
    }

    /// Two files of `input` in different modules and the first one's id.
    fn far_pair(
        graph: &Graph,
        input: &OwnedSceneInput,
    ) -> (atlas_core::NodeId, atlas_core::NodeId) {
        let city = &input.source.city;
        let a = 0usize;
        let b = (1..city.buildings.len())
            .find(|&b| {
                city.buildings[b].module != city.buildings[a].module
                    && city.modules[city.buildings[b].module as usize].parent
                        != city.modules[city.buildings[a].module as usize].parent
            })
            .expect("files in two districts");
        (graph.id(input.graph_ix[a]), graph.id(input.graph_ix[b]))
    }

    #[test]
    fn a_view_is_built_for_the_grain_and_cleared_closer_in() {
        let (graph, input) = city(3_000);
        let mut h = Highways::default();
        let mut t = h.take(vec![RibbonMsg::Source {
            graph: graph.clone(),
            input: input.clone(),
        }]);
        assert!(t.table_ms.is_some());
        // No grain yet: nothing to send, nothing was shown.
        assert!(h.output(&mut t).is_none());
        let mut t = h.take(vec![RibbonMsg::Grain(Some(Grain::District))]);
        let shown = h.output(&mut t).expect("district highways");
        assert!(t.view_ms.is_some());
        assert_eq!(shown.grain, Some(Grain::District));
        assert!(!shown.ribbons.is_empty() && shown.ribbons.len() <= MAX_RIBBONS);
        assert_eq!(
            &shown.ribbons[..],
            &view(&graph, &input, Grain::District)[..]
        );
        let mut t = h.take(vec![RibbonMsg::Grain(Some(Grain::Module))]);
        let modules = h.output(&mut t).expect("module highways");
        assert_eq!(
            &modules.ribbons[..],
            &view(&graph, &input, Grain::Module)[..]
        );
        // Files level and closer: cleared.
        let mut t = h.take(vec![RibbonMsg::Grain(None)]);
        let cleared = h.output(&mut t).expect("cleared");
        assert!(cleared.ribbons.is_empty());
        assert_eq!(cleared.grain, None);
        // Back out: the kept view, built once.
        let mut t = h.take(vec![RibbonMsg::Grain(Some(Grain::District))]);
        let again = h.output(&mut t).expect("district highways again");
        assert!(t.view_ms.is_none(), "the view was kept");
        assert!(Arc::ptr_eq(&again.ribbons, &shown.ribbons));
        // Nothing changed: nothing sent.
        let mut t = h.take(vec![RibbonMsg::Grain(Some(Grain::District))]);
        assert!(h.output(&mut t).is_none());
    }

    #[test]
    fn the_line_prints_for_zero_ribbons_with_the_table_time() {
        let t = StepTiming {
            table_ms: Some(1.5),
            patched: None,
            view_ms: Some(0.2),
        };
        assert_eq!(
            line(None, 0, &t, 12.4),
            "atlas highways: t_ms=12 grain=none ribbons=0 table_ms=1.5 patch_ms=- view_ms=0.2"
        );
    }

    /// A city with no edges at all: no ribbons, no view, nothing to send.
    fn no_edges() -> (Arc<Graph>, Arc<OwnedSceneInput>) {
        let mut p = atlas_graph::synth::SynthParams::new(200, 3);
        p.avg_out_degree = 0;
        lay_out(atlas_graph::synth::synth_with(&p))
    }

    #[test]
    fn a_city_with_no_highways_still_gets_its_line() {
        let (graph, input) = no_edges();
        let src = || RibbonMsg::Source {
            graph: graph.clone(),
            input: input.clone(),
        };
        // No grain known yet.
        let mut h = Highways::default();
        let (shown, t, _) = h.step(vec![src()], &mut || Ok(vec![])).unwrap();
        assert!(shown.is_none());
        let text = report(&h, &t, 7.0).expect("a line once the table is built");
        assert!(text.starts_with("atlas highways: t_ms=7 grain=none ribbons=0 table_ms="));
        // With a grain: still nothing to show, still a line.
        let mut h = Highways::default();
        let msgs = vec![RibbonMsg::Grain(Some(Grain::District)), src()];
        let (_, t, _) = h.step(msgs, &mut || Ok(vec![])).unwrap();
        assert!(report(&h, &t, 8.0).unwrap().contains("ribbons=0"));
        // A step that built nothing prints nothing.
        let (_, t, _) = h.step(vec![], &mut || Ok(vec![])).unwrap();
        assert!(report(&h, &t, 9.0).is_none());
    }

    #[test]
    fn history_landing_changes_no_highway() {
        let (graph, input) = city(3_000);
        let mut h = Highways::default();
        h.take(vec![
            RibbonMsg::Source {
                graph: graph.clone(),
                input: input.clone(),
            },
            RibbonMsg::Grain(Some(Grain::District)),
        ]);
        let before = h.output(&mut StepTiming::default()).unwrap();
        assert!(!before.ribbons.is_empty(), "the fixture must have highways");
        let table = h.table().cloned();
        // History lands: changes-with edges between far files.
        let mut files = Vec::new();
        for k in 0..30 {
            let n = input.graph_ix.len();
            let (a, b) = (
                graph.id(input.graph_ix[k * 5 % n]),
                graph.id(input.graph_ix[(k * 5 + n / 2) % n]),
            );
            let ix = graph.ix(a).unwrap();
            let mut list: Vec<FileEdge> = graph
                .out
                .row(ix)
                .map(|i| FileEdge {
                    dst: graph.id(graph.out.target[i]),
                    kind: graph.out.kind[i],
                    confidence: graph.out.confidence[i],
                    count: graph.out.count[i],
                })
                .collect();
            if a != b && !list.iter().any(|e| e.dst == b) && !files.iter().any(|(s, _)| *s == a) {
                list.push(FileEdge {
                    dst: b,
                    kind: EdgeKind::ChangesWith,
                    confidence: Confidence::Exact,
                    count: 7,
                });
                files.push((a, list));
            }
        }
        assert!(files.len() > 10);
        let mut next = (*graph).clone();
        next.apply_edges(&EdgeDelta { files }).unwrap();
        let mut t = h.take(vec![RibbonMsg::Edges(Arc::new(next))]);
        assert!(t.patched.is_some(), "the rows did change");
        assert!(h.output(&mut t).is_none(), "no highway changed");
        assert_eq!(h.table().cloned(), table);
    }

    #[test]
    fn new_connections_patch_the_table_like_a_fresh_build() {
        let (graph, input) = city(3_000);
        let mut h = Highways::default();
        h.take(vec![
            RibbonMsg::Source {
                graph: graph.clone(),
                input: input.clone(),
            },
            RibbonMsg::Grain(Some(Grain::District)),
        ]);
        let before = h.output(&mut StepTiming::default()).unwrap();
        // A save adds an import between two districts, and another file
        // loses all its edges.
        let (a, b) = far_pair(&graph, &input);
        let mut out_a: Vec<FileEdge> = graph
            .out
            .row(graph.ix(a).unwrap())
            .map(|i| FileEdge {
                dst: graph.id(graph.out.target[i]),
                kind: graph.out.kind[i],
                confidence: graph.out.confidence[i],
                count: graph.out.count[i],
            })
            .filter(|e| e.dst != b)
            .collect();
        out_a.push(FileEdge {
            dst: b,
            kind: EdgeKind::Imports,
            confidence: Confidence::Exact,
            count: 1,
        });
        let c = graph.id(input.graph_ix[7]);
        let mut next = (*graph).clone();
        next.apply_edges(&EdgeDelta {
            files: vec![(a, out_a), (c, Vec::new())],
        })
        .unwrap();
        let next = Arc::new(next);
        let mut t = h.take(vec![RibbonMsg::Edges(next.clone())]);
        let (changed, _) = t.patched.expect("patched");
        assert!((1..=2).contains(&changed), "{changed} rows changed");
        assert!(t.table_ms.is_none());
        assert_eq!(h.table(), Some(&table_from_graph(&next, &input, &[])));
        let after = h.output(&mut t).expect("highways changed");
        assert_eq!(
            &after.ribbons[..],
            &view(&next, &input, Grain::District)[..]
        );
        let count = |s: &[Ribbon]| s.iter().map(|r| u64::from(r.count)).sum::<u64>();
        assert_ne!(count(&before.ribbons), count(&after.ribbons));
        // The same graph again: nothing to do.
        let mut t = h.take(vec![RibbonMsg::Edges(next.clone())]);
        assert!(t.patched.is_none());
        assert!(h.output(&mut t).is_none());
        // An import inside one module: the table's inside count changes,
        // the highways do not, and nothing is sent.
        let city = &input.source.city;
        let (x, y) = (0..city.buildings.len())
            .flat_map(|x| (x + 1..city.buildings.len()).map(move |y| (x, y)))
            .find(|&(x, y)| city.buildings[x].module == city.buildings[y].module)
            .expect("two files in one module");
        let (xi, y) = (input.graph_ix[x], next.id(input.graph_ix[y]));
        // Its other edges stay; one more to a file of its own module.
        let mut row: Vec<FileEdge> = next
            .out
            .row(xi)
            .map(|i| FileEdge {
                dst: next.id(next.out.target[i]),
                kind: next.out.kind[i],
                confidence: next.out.confidence[i],
                count: next.out.count[i],
            })
            .filter(|e| !(e.dst == y && e.kind == EdgeKind::Imports))
            .collect();
        row.push(FileEdge {
            dst: y,
            kind: EdgeKind::Imports,
            confidence: Confidence::Exact,
            count: 7,
        });
        let mut inside = (*next).clone();
        inside
            .apply_edges(&EdgeDelta {
                files: vec![(next.id(xi), row)],
            })
            .unwrap();
        let mut t = h.take(vec![RibbonMsg::Edges(Arc::new(inside))]);
        assert!(t.patched.is_some_and(|p| p.0 == 1));
        assert!(
            h.output(&mut t).is_none(),
            "an edge inside a module sent highways"
        );
    }

    #[test]
    fn edges_over_other_nodes_wait_for_their_source_and_bursts_merge() {
        let (graph, input) = city(2_000);
        let (other, other_input) = city(2_500);
        let mut h = Highways::default();
        h.take(vec![RibbonMsg::Source {
            graph: graph.clone(),
            input: input.clone(),
        }]);
        let table = h.table().cloned();
        // A structural change: its graph is not patched in.
        let t = h.take(vec![RibbonMsg::Edges(other.clone())]);
        assert!(t.patched.is_none());
        assert_eq!(h.table().cloned(), table);
        // A burst: the last source wins, edges before it are dropped.
        let t = h.take(vec![
            RibbonMsg::Edges(other.clone()),
            RibbonMsg::Source {
                graph: other.clone(),
                input: other_input.clone(),
            },
            RibbonMsg::Grain(Some(Grain::Module)),
        ]);
        assert!(t.table_ms.is_some() && t.patched.is_none());
        assert_eq!(
            h.table(),
            Some(&table_from_graph(&other, &other_input, &[]))
        );
        let shown = h.output(&mut StepTiming::default()).unwrap();
        assert_eq!(
            &shown.ribbons[..],
            &view(&other, &other_input, Grain::Module)[..]
        );
    }

    #[test]
    fn the_thread_sends_highways_and_wakes_the_main_thread() {
        let (graph, input) = city(1_000);
        let (out, rx) = std::sync::mpsc::channel();
        let woke = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let w = woke.clone();
        let wake: Waker = Arc::new(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let tx = spawn(out, wake).unwrap();
        tx.send(RibbonMsg::Grain(Some(Grain::District))).unwrap();
        tx.send(RibbonMsg::Source {
            graph: graph.clone(),
            input: input.clone(),
        })
        .unwrap();
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("highways");
        let RepoUpdate::Ribbons(shown) = got else {
            panic!("not highways");
        };
        assert_eq!(
            &shown.ribbons[..],
            &view(&graph, &input, Grain::District)[..]
        );
        // The wake follows the send.
        let end = Instant::now() + std::time::Duration::from_secs(30);
        while woke.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            assert!(Instant::now() < end, "the main thread was not woken");
            std::thread::yield_now();
        }
        // Every sender gone: the thread ends and drops its sender.
        drop(tx);
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(30)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    /// What the ribbon thread costs at 100,000 and 1,000,000 synthetic files
    /// (`ATLAS_HIGHWAY_FILES` takes a list): table build, one view per
    /// grain, and a save that changes one file's edges (the compare of
    /// every out-row, the patch and the new view). Printed, not asserted.
    #[test]
    #[ignore = "measurement; run with --release --ignored --nocapture"]
    fn measure_highway_steps() {
        let sizes: Vec<u32> = std::env::var("ATLAS_HIGHWAY_FILES")
            .ok()
            .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
            .unwrap_or_else(|| vec![100_000, 1_000_000]);
        for n in sizes {
            let t = Instant::now();
            let (graph, input) = city(n);
            let setup = ms(t);
            let mut h = Highways::default();
            let mut t = h.take(vec![RibbonMsg::Source {
                graph: graph.clone(),
                input: input.clone(),
            }]);
            let mut views = Vec::new();
            for g in [Grain::District, Grain::Module] {
                h.take(vec![RibbonMsg::Grain(Some(g))]);
                let shown = h.want(&mut t);
                views.push((shown.len(), t.view_ms.take().unwrap_or(0.0)));
            }
            let (a, b) = far_pair(&graph, &input);
            let mut next = (*graph).clone();
            next.apply_edges(&EdgeDelta {
                files: vec![(
                    a,
                    vec![FileEdge {
                        dst: b,
                        kind: EdgeKind::Imports,
                        confidence: Confidence::Exact,
                        count: 1,
                    }],
                )],
            })
            .unwrap();
            let next = Arc::new(next);
            let t0 = Instant::now();
            let mut step = h.take(vec![RibbonMsg::Edges(next)]);
            let _ = h.output(&mut step);
            let save = ms(t0);
            let (rows, patch) = step.patched.unwrap();
            let table_mb = h.table().unwrap().heap_bytes() as f64 / 1e6;
            println!(
                "{n} files (setup {setup:.0} ms): table {:.1} ms; district view {} ribbons {:.1} ms; \
                 module view {} ribbons {:.1} ms; save: {rows} rows changed, compare and patch \
                 {patch:.1} ms, module view {:.1} ms, total {save:.1} ms; table heap {table_mb:.1} MB",
                t.table_ms.unwrap(),
                views[0].0,
                views[0].1,
                views[1].0,
                views[1].1,
                step.view_ms.unwrap_or(0.0),
            );
        }
    }

    /// A small seeded generator (no dependency for one test).
    struct Seeded(u64);

    impl Seeded {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % n as u64) as usize
        }
    }

    /// `rounds` seeded saves on `graph`: each replaces the outgoing edges of
    /// one to three files with a random list (empty, kinds, confidences
    /// and counts mixed). After every save the patched table must equal a
    /// table built fresh from the new graph, and the view its view.
    fn seeded_edits(graph: Arc<Graph>, input: Arc<OwnedSceneInput>, rounds: u32, seed: u64) {
        let mut rng = Seeded(seed);
        let files: Vec<atlas_core::NodeId> =
            input.graph_ix.iter().map(|&ix| graph.id(ix)).collect();
        let mut h = Highways::default();
        h.take(vec![
            RibbonMsg::Source {
                graph: graph.clone(),
                input: input.clone(),
            },
            RibbonMsg::Grain(Some(Grain::Module)),
        ]);
        let mut now = graph;
        let mut patched_rows = 0;
        for round in 0..rounds {
            let mut delta = EdgeDelta::default();
            for _ in 0..=rng.below(3) {
                let src = files[rng.below(files.len())];
                if delta.files.iter().any(|(f, _)| *f == src) {
                    continue;
                }
                let mut list: Vec<FileEdge> = Vec::new();
                for _ in 0..rng.below(6) {
                    let dst = files[rng.below(files.len())];
                    let kind = EdgeKind::ALL[rng.below(EdgeKind::ALL.len())];
                    if dst == src || list.iter().any(|e| e.dst == dst && e.kind == kind) {
                        continue;
                    }
                    list.push(FileEdge {
                        dst,
                        kind,
                        confidence: Confidence::ALL[rng.below(Confidence::ALL.len())],
                        count: 1 + rng.below(20) as u32,
                    });
                }
                delta.files.push((src, list));
            }
            let mut next = (*now).clone();
            next.apply_edges(&delta).unwrap();
            let next = Arc::new(next);
            let mut t = h.take(vec![RibbonMsg::Edges(next.clone())]);
            patched_rows += t.patched.map_or(0, |p| p.0);
            assert_eq!(
                h.table(),
                Some(&table_from_graph(&next, &input, &[])),
                "round {round}: the patched table is off a fresh build"
            );
            let _ = h.output(&mut t);
            assert_eq!(
                h.sent.as_deref().unwrap_or(&[]),
                &view(&next, &input, Grain::Module)[..],
                "round {round}"
            );
            now = next;
        }
        assert!(patched_rows > 0, "the edits changed nothing");
    }

    #[test]
    fn seeded_edits_patch_like_a_fresh_build_on_the_fixture() {
        let (graph, input) = fixture();
        seeded_edits(graph, input, 200, 11);
    }

    #[test]
    fn seeded_edits_patch_like_a_fresh_build_on_a_synthetic_city() {
        let (graph, input) = city(3_000);
        seeded_edits(graph, input, 200, 12);
    }

    /// A view built while newer messages came is stale and never sent.
    #[test]
    fn a_stale_view_is_dropped_not_shown() {
        let (graph, input) = city(2_000);
        let (other, other_input) = city(2_500);
        let mut h = Highways::default();
        // The grain moved on while the district view was built.
        let mut later = vec![vec![RibbonMsg::Grain(Some(Grain::Module))], Vec::new()].into_iter();
        let (shown, _, stale) = h
            .step(
                vec![
                    RibbonMsg::Source {
                        graph: graph.clone(),
                        input: input.clone(),
                    },
                    RibbonMsg::Grain(Some(Grain::District)),
                ],
                &mut || Ok(later.next().unwrap()),
            )
            .unwrap();
        assert_eq!(stale, 1);
        let shown = shown.unwrap();
        assert_eq!(shown.grain, Some(Grain::Module));
        assert_eq!(&shown.ribbons[..], &view(&graph, &input, Grain::Module)[..]);
        // A newer city came while the view of the old one was built.
        let mut later = vec![
            vec![RibbonMsg::Source {
                graph: other.clone(),
                input: other_input.clone(),
            }],
            Vec::new(),
        ]
        .into_iter();
        let (shown, timing, stale) = h
            .step(vec![RibbonMsg::Grain(Some(Grain::District))], &mut || {
                Ok(later.next().unwrap())
            })
            .unwrap();
        assert_eq!(stale, 1);
        assert!(timing.table_ms.is_some());
        assert_eq!(
            &shown.unwrap().ribbons[..],
            &view(&other, &other_input, Grain::District)[..]
        );
        // The senders went away meanwhile: nothing is sent.
        assert!(
            h.step(vec![RibbonMsg::Grain(Some(Grain::Module))], &mut || Err(()))
                .is_none()
        );
    }
}
