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
use atlas_scene::from_graph::OwnedSceneInput;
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
            let table = table_from_graph(&graph, &input, &[]);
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
            if table.apply(city, &before, &after).is_err() {
                // Never expected: the table holds what `old` holds. A fresh
                // build is always right.
                *table = table_from_graph(&graph, input, &[]);
            }
            self.views = [None, None];
        }
        *old = graph;
        timing.patched = Some((changed, ms(t)));
    }

    /// What the main thread should hold now, when it differs from what it
    /// holds; builds the view if needed.
    pub fn output(&mut self, timing: &mut StepTiming) -> Option<RibbonsShown> {
        let want: Arc<[Ribbon]> = match (self.grain, &self.basis) {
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
                                ..ViewParams::default()
                            },
                        );
                        timing.view_ms = Some(ms(t));
                        let v: Arc<[Ribbon]> = set.ribbons.into();
                        *view = Some(v.clone());
                        v
                    }
                }
            }
            _ => Arc::from(Vec::new()),
        };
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

    /// The table's rows and totals, for tests.
    #[must_use]
    pub fn table(&self) -> Option<&RibbonTable> {
        self.basis.as_ref().map(|(_, _, t)| t)
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// Runs the ribbon thread until every sender is gone.
pub fn run(rx: &Receiver<RibbonMsg>, out: &Sender<RepoUpdate>, wake: &Waker) {
    let mut h = Highways::default();
    while let Ok(first) = rx.recv() {
        let mut msgs = vec![first];
        loop {
            match rx.try_recv() {
                Ok(m) => msgs.push(m),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let mut timing = h.take(msgs);
        if let Some(shown) = h.output(&mut timing) {
            if timing.table_ms.is_some() || timing.view_ms.is_some() {
                eprintln!("{}", line(&shown, &timing));
            }
            if out.send(RepoUpdate::Ribbons(shown)).is_err() {
                return;
            }
            wake();
        }
    }
}

/// The timing line of a step that built something.
fn line(shown: &RibbonsShown, t: &StepTiming) -> String {
    let grain = match shown.grain {
        Some(Grain::District) => "district",
        Some(Grain::Module) => "module",
        None => "none",
    };
    let opt = |v: Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:.1}"));
    format!(
        "atlas highways: grain={grain} ribbons={} table_ms={} patch_ms={} view_ms={}",
        shown.ribbons.len(),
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
        let graph = atlas_graph::synth::synth_graph(files, 3);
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
        let mut t = h.take(vec![RibbonMsg::Edges(next)]);
        assert!(t.patched.is_none());
        assert!(h.output(&mut t).is_none());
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
        assert!(woke.load(std::sync::atomic::Ordering::SeqCst) >= 1);
        // Every sender gone: the thread ends and drops its sender.
        drop(tx);
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(30)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        ));
    }
}
