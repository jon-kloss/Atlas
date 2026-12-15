//! Live updates (#141, SDD 18.2 "Incremental updates", 13.1, 17.3
//! "Updating", 19): while a repository is open, the watcher's batches go
//! through the incremental pipeline of `atlas_index::IndexSession` (#82),
//! and each change it publishes reaches the map as a scene diff and the
//! interface as `filesChanged` and `layoutChanged`.
//!
//! - **Lifecycle.** After the first `Ready` the repository thread hands the
//!   index's writer lock to a [`LiveIndex`], opened on a helper thread so
//!   the map stays usable while it catches up with the disk (its catch-up
//!   is also what refreshes a warm start). A rebuild stops it and starts it
//!   again after the run. It is stopped before the session ends, so no
//!   watch handle outlives the window.
//! - **Merging.** Changes that arrive while one is being shown are merged
//!   ([`merge`]) and shown in one run; the watcher itself merges raw events
//!   that arrive while the pipeline is busy into its next batch. Neither
//!   queue grows without bound.
//! - **Layout.** [`layout_changes`] turns a change into the rules for change
//!   of SDD 4.3 for `LiveLayout::apply`: new files and containers, deleted
//!   files, renames and moves, and new sizes (rule 3).
//! - **Failure.** When the watcher cannot start, the session keeps the last
//!   index on screen without live updates and the snapshot says why.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use atlas_core::{FileKind, MetricKey, NodeId, NodeKind, Result};
use atlas_graph::{Graph, Store};
use atlas_index::measure::MeasureSummary;
use atlas_index::{
    GraphChange, HistoryListener, IndexEvent, IndexSession, LinkListener, Moved, SessionOptions,
    StopTimes,
};
use atlas_layout::model::{ContainerIn, Measure};
use atlas_layout::{Change, LiveLayout};

/// Most node ids one `filesChanged` names (#141); `more` says there were
/// others.
pub const MAX_CHANGED_NODES: usize = 100;

/// The notice the interface shows while live updates are off.
pub const LIVE_OFF_NOTICE: &str =
    "Live updates are off: changes on disk do not reach the map. Rebuild the index to refresh.";

/// Where events of a live index go: any thread.
pub type LiveEvents = Box<dyn Fn(IndexEvent) + Send + Sync>;

/// Where a live index with links says which files' connections changed
/// (#422): after each link update and each step of its background pass, on
/// the thread that ran it.
pub type LiveLinks = LinkListener;

/// Where a live index with history says how reading the git history goes
/// (#443), on the thread that reads it.
pub type LiveHistory = HistoryListener;

/// What a background measure run tells: its summary, `None` when the
/// measures were current already.
pub type MeasureDone = Box<dyn FnOnce(Result<Option<MeasureSummary>>) + Send>;

/// An index that follows the files on disk: the real one is
/// [`IndexSession`]; tests use a fake.
pub trait LiveIndex: Send {
    /// The structure graph as it is now. Never changes; the index copies
    /// it before its next change while it is held.
    fn snapshot(&self) -> Arc<Graph>;
    /// Runs `f` on the store, updates held off meanwhile. Never called
    /// while the graph lock is held.
    fn with_store(&self, f: &mut dyn FnMut(&Store)) -> Result<()>;
    /// Stops watching and releases the index. Returns how long each part
    /// took.
    fn shutdown(self: Box<Self>) -> StopTimes;
    /// Measures again in the background when the stored measures are stale
    /// (#422); `done` is called once, from any thread. An index without
    /// links has nothing to measure.
    fn measure(&self, done: MeasureDone) {
        done(Ok(None));
    }
    /// What its SCIP index gave so far (#457); `None` without one.
    fn scip(&self) -> Option<atlas_index::ScipReport> {
        None
    }
}

/// Starts a [`LiveIndex`] for a repository whose index is current.
pub trait LiveStarter: Send + Sync + 'static {
    /// Opens the live index of the canonical `root`, its index in the
    /// cache folder under `cache_root`. Blocks while it catches up with the
    /// disk; `events` gets its events from then on, from any thread, and
    /// `links` hears of connection changes when the index keeps them.
    fn start(
        &self,
        root: &Path,
        cache_root: &Path,
        events: LiveEvents,
        links: LiveLinks,
    ) -> Result<Box<dyn LiveIndex>>;
    /// Whether the indexes it starts find and keep connections (#422).
    fn links(&self) -> bool {
        false
    }
    /// [`LiveStarter::start`] for an index that also reads the git history
    /// in the background and tells `history` how it goes (#443). A starter
    /// that does not read history ignores `history`.
    fn start_with_history(
        &self,
        root: &Path,
        cache_root: &Path,
        events: LiveEvents,
        links: LiveLinks,
        history: LiveHistory,
    ) -> Result<Box<dyn LiveIndex>> {
        let _ = history;
        self.start(root, cache_root, events, links)
    }
}

impl LiveIndex for IndexSession {
    fn snapshot(&self) -> Arc<Graph> {
        IndexSession::snapshot(self)
    }

    fn with_store(&self, f: &mut dyn FnMut(&Store)) -> Result<()> {
        IndexSession::with_store(self, |s| f(s))
    }

    fn shutdown(self: Box<Self>) -> StopTimes {
        IndexSession::shutdown(*self)
    }

    fn measure(&self, done: MeasureDone) {
        self.measure_in_background(done);
    }

    fn scip(&self) -> Option<atlas_index::ScipReport> {
        self.scip_report()
    }
}

/// The real live index: `IndexSession` with its file watcher.
#[derive(Clone, Copy, Debug)]
pub struct Watching {
    /// Parse workers; 0 is the core count minus one (SDD 18.6).
    pub threads: usize,
    /// Keep connections current and hold them in the graph (#422). On by
    /// default.
    pub links: bool,
    /// Read the git history and blame in the background (#443). On by
    /// default.
    pub history: bool,
}

impl Default for Watching {
    fn default() -> Self {
        Watching {
            threads: 0,
            links: true,
            history: true,
        }
    }
}

impl Watching {
    fn open(
        &self,
        root: &Path,
        cache_root: &Path,
        events: LiveEvents,
        links: LiveLinks,
        history: Option<LiveHistory>,
    ) -> Result<Box<dyn LiveIndex>> {
        let mut opts = SessionOptions::new(root);
        opts.threads = self.threads;
        opts.cache_root = Some(cache_root.to_path_buf());
        opts.links = self.links;
        opts.on_links = self.links.then_some(links);
        opts.history = self.history && history.is_some();
        opts.on_history = history.filter(|_| self.history);
        // The full-text table is filled after the city is ready (#436).
        opts.text = true;
        // A SCIP index asked for or remembered (#457); links read it.
        opts.scip = super::scip::for_open(cache_root, root).filter(|_| self.links);
        Ok(Box::new(IndexSession::open(&opts, events)?))
    }
}

impl LiveStarter for Watching {
    fn start(
        &self,
        root: &Path,
        cache_root: &Path,
        events: LiveEvents,
        links: LiveLinks,
    ) -> Result<Box<dyn LiveIndex>> {
        self.open(root, cache_root, events, links, None)
    }

    fn start_with_history(
        &self,
        root: &Path,
        cache_root: &Path,
        events: LiveEvents,
        links: LiveLinks,
        history: LiveHistory,
    ) -> Result<Box<dyn LiveIndex>> {
        self.open(root, cache_root, events, links, Some(history))
    }

    fn links(&self) -> bool {
        self.links
    }
}

/// No live updates: the starter for tools that only open (`open` example)
/// and the fallback when watching is unwanted.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLive;

impl LiveStarter for NoLive {
    fn start(&self, _: &Path, _: &Path, _: LiveEvents, _: LiveLinks) -> Result<Box<dyn LiveIndex>> {
        Err(atlas_core::AtlasError::Invalid(
            "live updates are not enabled".into(),
        ))
    }
}

/// `a` followed by `b`, as one change. A node removed and added again is
/// updated; one added and removed again never existed.
pub fn merge(a: &mut GraphChange, b: GraphChange) {
    let mut added: BTreeSet<NodeId> = a.added.iter().copied().collect();
    let mut removed: BTreeSet<NodeId> = a.removed.iter().copied().collect();
    let mut updated: BTreeSet<NodeId> = a.updated.iter().copied().collect();
    let mut symbols: BTreeSet<NodeId> = a.symbols_changed.iter().copied().collect();
    let mut moved: BTreeMap<NodeId, Moved> = a.moved.drain(..).map(|m| (m.id, m)).collect();
    let mut sizes: BTreeMap<NodeId, (u32, u32)> = a
        .size_changed
        .iter()
        .map(|&(id, o, n)| (id, (o, n)))
        .collect();
    let mut born_and_gone = BTreeSet::new();
    for id in b.removed {
        if added.remove(&id) {
            born_and_gone.insert(id);
        } else {
            removed.insert(id);
        }
        updated.remove(&id);
        symbols.remove(&id);
        moved.remove(&id);
        sizes.remove(&id);
    }
    for id in b.added {
        if removed.remove(&id) {
            updated.insert(id);
            symbols.insert(id);
        } else {
            added.insert(id);
        }
    }
    for id in b.updated {
        if !added.contains(&id) {
            updated.insert(id);
        }
    }
    symbols.extend(b.symbols_changed);
    for m in b.moved {
        match moved.get_mut(&m.id) {
            Some(old) => old.to = m.to,
            None => {
                moved.insert(m.id, m);
            }
        }
    }
    for (id, old, new) in b.size_changed {
        sizes
            .entry(id)
            .and_modify(|s| s.1 = new)
            .or_insert((old, new));
    }
    for id in &born_and_gone {
        updated.remove(id);
        symbols.remove(id);
    }
    moved.retain(|_, m| m.from != m.to);
    a.added = added.into_iter().collect();
    a.removed = removed.into_iter().collect();
    a.updated = updated.into_iter().collect();
    a.symbols_changed = symbols.into_iter().collect();
    a.moved = moved.into_values().collect();
    a.size_changed = sizes
        .into_iter()
        .filter(|&(_, (o, n))| o != n)
        .map(|(id, (o, n))| (id, o, n))
        .collect();
}

/// Whether a change can move plots: anything added, removed or moved.
/// Other changes only resize (rule 3) or repaint.
#[must_use]
pub fn is_structural(change: &GraphChange) -> bool {
    !change.added.is_empty() || !change.removed.is_empty() || !change.moved.is_empty()
}

/// Every id a change names, each once, sorted; at most
/// [`MAX_CHANGED_NODES`], and whether there were more.
#[must_use]
pub fn named_nodes(change: &GraphChange) -> (Vec<NodeId>, bool) {
    let mut all: BTreeSet<NodeId> = BTreeSet::new();
    all.extend(&change.added);
    all.extend(&change.removed);
    all.extend(&change.updated);
    all.extend(&change.symbols_changed);
    all.extend(change.size_changed.iter().map(|s| s.0));
    let more = all.len() > MAX_CHANGED_NODES;
    (all.into_iter().take(MAX_CHANGED_NODES).collect(), more)
}

/// The layout measure of the file at `id`, as the survey measures it.
#[must_use]
pub fn measure_of(graph: &Graph, id: NodeId) -> Option<Measure> {
    let ix = graph.ix(id)?;
    if graph.kind(ix) != NodeKind::File {
        return None;
    }
    let asset = graph.subkind(ix).file_kind(NodeKind::File) == Some(FileKind::Asset);
    Some(if asset {
        Measure::AssetBytes(graph.metric(MetricKey::Bytes, ix).unwrap_or(1.0) as u64)
    } else {
        Measure::Lines(graph.metric(MetricKey::Loc, ix).unwrap_or(0.0) as u32)
    })
}

fn is_file(graph: &Graph, id: NodeId) -> bool {
    graph.ix(id).is_some_and(|ix| {
        ix & atlas_graph::memory::SYMBOL_BIT == 0 && graph.kind(ix) == NodeKind::File
    })
}

/// The rules-for-change batch that brings `live` to `graph` after
/// `change`. `tree` is the plan tree of `graph`, needed when the change is
/// structural ([`is_structural`]); without it only sizes are compared.
#[must_use]
pub fn layout_changes(
    live: &LiveLayout,
    graph: &Graph,
    tree: Option<&ContainerIn>,
    change: &GraphChange,
) -> Vec<Change> {
    let mut out = Vec::new();
    // Rule 2: files with a plot that are no longer files of the graph.
    let mut gone: BTreeSet<NodeId> = change
        .removed
        .iter()
        .copied()
        .filter(|&id| live.plot(id).is_some() && !is_file(graph, id))
        .collect();
    // Rules 1 and 5 from the tree: new files in known containers, new
    // containers with all they hold, and files whose container or path
    // changed.
    let mut touched: BTreeSet<NodeId> = BTreeSet::new();
    if let Some(tree) = tree {
        let moved: BTreeSet<NodeId> = change.moved.iter().map(|m| m.id).collect();
        let mut in_tree = BTreeSet::new();
        walk(live, tree, &moved, &mut out, &mut touched, &mut in_tree);
        // A file with a plot that the tree left out (it became ignored or
        // generated away from the layout) goes too.
        for &id in &change.updated {
            if live.plot(id).is_some() && !in_tree.contains(&id) && is_file(graph, id) {
                gone.insert(id);
            }
        }
    }
    out.extend(gone.iter().map(|&id| Change::Remove(id)));
    // Rule 3: new sizes of files that keep their plot.
    let mut sized: BTreeSet<NodeId> = change.size_changed.iter().map(|s| s.0).collect();
    // An asset's measure is its byte count, which the change does not list.
    sized.extend(change.updated.iter().copied().filter(|&id| {
        graph
            .ix(id)
            .is_some_and(|ix| graph.subkind(ix).file_kind(NodeKind::File) == Some(FileKind::Asset))
    }));
    for id in sized {
        if gone.contains(&id) || live.plot(id).is_none() || touched_as_new(&out, id) {
            continue;
        }
        if let Some(m) = measure_of(graph, id) {
            out.push(Change::Measure(id, m));
        }
    }
    out
}

/// Whether `id` is added by a change of `out` (it cannot be measured too).
fn touched_as_new(out: &[Change], id: NodeId) -> bool {
    out.iter().any(|c| match c {
        Change::Add(f, _) => f.id == id,
        Change::AddContainer(c, _) => contains_file(c, id),
        _ => false,
    })
}

fn contains_file(c: &ContainerIn, id: NodeId) -> bool {
    c.files.iter().any(|f| f.id == id) || c.children.iter().any(|k| contains_file(k, id))
}

fn walk(
    live: &LiveLayout,
    c: &ContainerIn,
    moved: &BTreeSet<NodeId>,
    out: &mut Vec<Change>,
    touched: &mut BTreeSet<NodeId>,
    in_tree: &mut BTreeSet<NodeId>,
) {
    for f in &c.files {
        in_tree.insert(f.id);
        match live.plot(f.id) {
            None => out.push(Change::Add(f.clone(), c.id)),
            Some(p) if p.parent != c.id || moved.contains(&f.id) => {
                touched.insert(f.id);
                out.push(Change::Rename {
                    id: f.id,
                    new_path: f.path.clone(),
                    new_parent: c.id,
                });
            }
            Some(_) => {}
        }
    }
    for k in &c.children {
        if live.container(k.id).is_some() {
            walk(live, k, moved, out, touched, in_tree);
        } else {
            collect_ids(k, in_tree);
            out.push(Change::AddContainer(k.clone(), c.id));
        }
    }
}

fn collect_ids(c: &ContainerIn, ids: &mut BTreeSet<NodeId>) {
    ids.extend(c.files.iter().map(|f| f.id));
    for k in &c.children {
        collect_ids(k, ids);
    }
}

/// The timing of one live run (#141). Watcher delivery to the store and
/// graph updated, then the layout and scene diff built on the repository
/// thread, then the diff applied on the main thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UpdateTiming {
    /// Paths the watcher batches named.
    pub files: u64,
    /// From the first batch's delivery to the index (store and graph)
    /// updated, ms.
    pub watch_to_index_ms: f64,
    /// Layout, scene input and diff on the repository thread, ms.
    pub index_ms: f64,
    /// From the diff sent to the main thread having applied it, ms. `None`
    /// until then.
    pub apply_ms: Option<f64>,
    /// The run shows the live index's catch-up with the disk while it
    /// opened, not a save (#273): `watch_to_index_ms` is then the catch-up
    /// walk and update.
    pub catch_up: bool,
}

impl UpdateTiming {
    /// The line printed per run. No paths.
    #[must_use]
    pub fn line(&self) -> String {
        let apply = self
            .apply_ms
            .map_or_else(|| "n/a".to_owned(), |a| format!("{a:.1}"));
        if self.catch_up {
            // Not a save: kept apart so save timings are not read from it.
            return format!(
                "atlas catch-up: catch_up_ms={:.1} index_ms={:.1} apply_ms={apply}",
                self.watch_to_index_ms, self.index_ms,
            );
        }
        format!(
            "atlas update: files={} watch_to_index_ms={:.1} index_ms={:.1} apply_ms={apply}",
            self.files, self.watch_to_index_ms, self.index_ms,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::RepoPath;
    use atlas_layout::model::FileIn;

    fn id(n: u64) -> NodeId {
        NodeId(n)
    }

    #[test]
    fn a_catch_up_line_is_not_an_update_line() {
        let t = UpdateTiming {
            files: 1,
            watch_to_index_ms: 244.8,
            index_ms: 14.5,
            apply_ms: Some(0.6),
            catch_up: false,
        };
        assert_eq!(
            t.line(),
            "atlas update: files=1 watch_to_index_ms=244.8 index_ms=14.5 apply_ms=0.6"
        );
        let c = UpdateTiming {
            catch_up: true,
            apply_ms: None,
            ..t
        };
        assert_eq!(
            c.line(),
            "atlas catch-up: catch_up_ms=244.8 index_ms=14.5 apply_ms=n/a"
        );
    }

    fn mv(n: u64, from: &str, to: &str) -> Moved {
        Moved {
            id: id(n),
            from: RepoPath::try_from(from).unwrap(),
            to: RepoPath::try_from(to).unwrap(),
        }
    }

    #[test]
    fn merge_keeps_the_net_change() {
        let mut a = GraphChange {
            added: vec![id(1), id(2)],
            removed: vec![id(3)],
            updated: vec![id(4)],
            moved: vec![mv(4, "a.rs", "b.rs")],
            symbols_changed: vec![id(4)],
            size_changed: vec![(id(4), 10, 20), (id(5), 1, 2)],
        };
        merge(
            &mut a,
            GraphChange {
                // 2 was added and is gone again; 3 is back.
                added: vec![id(3)],
                removed: vec![id(2)],
                updated: vec![id(4), id(6)],
                moved: vec![mv(4, "b.rs", "c.rs")],
                symbols_changed: vec![id(6)],
                size_changed: vec![(id(4), 20, 30), (id(5), 2, 1)],
            },
        );
        assert_eq!(a.added, vec![id(1)]);
        assert!(a.removed.is_empty());
        assert_eq!(a.updated, vec![id(3), id(4), id(6)]);
        assert_eq!(a.moved, vec![mv(4, "a.rs", "c.rs")]);
        assert_eq!(a.symbols_changed, vec![id(3), id(4), id(6)]);
        // 5 went back to its old size: not a change.
        assert_eq!(a.size_changed, vec![(id(4), 10, 30)]);
    }

    #[test]
    fn merging_a_move_back_is_no_move() {
        let mut a = GraphChange {
            moved: vec![mv(7, "x.rs", "y.rs")],
            updated: vec![id(7)],
            ..GraphChange::default()
        };
        merge(
            &mut a,
            GraphChange {
                moved: vec![mv(7, "y.rs", "x.rs")],
                updated: vec![id(7)],
                ..GraphChange::default()
            },
        );
        assert!(a.moved.is_empty());
        assert!(!is_structural(&a));
    }

    #[test]
    fn named_nodes_are_capped() {
        let c = GraphChange {
            updated: (0..150).map(id).collect(),
            ..GraphChange::default()
        };
        let (ids, more) = named_nodes(&c);
        assert_eq!(ids.len(), MAX_CHANGED_NODES);
        assert!(more);
        let (ids, more) = named_nodes(&GraphChange {
            added: vec![id(1)],
            size_changed: vec![(id(1), 1, 2)],
            ..GraphChange::default()
        });
        assert_eq!((ids, more), (vec![id(1)], false));
    }

    fn file(n: u64, lines: u32, path: &str) -> FileIn {
        FileIn {
            id: id(n),
            measure: Measure::Lines(lines),
            first_commit: n as i64,
            path: path.as_bytes().to_vec(),
        }
    }

    fn folder(n: u64, path: &str, files: Vec<FileIn>, children: Vec<ContainerIn>) -> ContainerIn {
        ContainerIn {
            id: id(n),
            kind: atlas_layout::model::ContainerKind::Module,
            role: atlas_layout::model::Role::Library,
            pinned_order: None,
            first_commit: 0,
            path: path.as_bytes().to_vec(),
            children,
            files,
        }
    }

    fn graph_of(tree: &ContainerIn) -> Graph {
        use atlas_core::{Lang, NodeFlags, Subkind};
        fn rows(
            c: &ContainerIn,
            out: &mut Vec<atlas_graph::NodeRow>,
            m: &mut Vec<(NodeId, MetricKey, f64)>,
        ) {
            for f in &c.files {
                let p = RepoPath::try_from(std::str::from_utf8(&f.path).unwrap()).unwrap();
                out.push(atlas_graph::NodeRow {
                    id: f.id,
                    parent: None,
                    kind: NodeKind::File,
                    subkind: Subkind::from(FileKind::Source),
                    name: String::from_utf8_lossy(&f.path).into_owned(),
                    path: p,
                    file: None,
                    start_line: 0,
                    end_line: 0,
                    lang: Lang::Rust,
                    flags: NodeFlags::EMPTY,
                    content_hash: None,
                });
                if let Measure::Lines(l) = f.measure {
                    m.push((f.id, MetricKey::Loc, f64::from(l)));
                }
            }
            for k in &c.children {
                rows(k, out, m);
            }
        }
        let mut r = Vec::new();
        let mut m = Vec::new();
        rows(tree, &mut r, &mut m);
        let mut store = Store::in_memory().unwrap();
        store
            .write(|w| {
                w.upsert_nodes(&r)?;
                w.set_metrics(&m)
            })
            .unwrap();
        Graph::load(&store, atlas_graph::Load::Structure).unwrap()
    }

    fn city() -> ContainerIn {
        folder(
            100,
            "",
            vec![],
            vec![
                folder(
                    101,
                    "a",
                    (1..=6)
                        .map(|i| file(i, 20, &format!("a/f{i}.rs")))
                        .collect(),
                    vec![],
                ),
                folder(
                    102,
                    "b",
                    (7..=9)
                        .map(|i| file(i, 20, &format!("b/f{i}.rs")))
                        .collect(),
                    vec![],
                ),
            ],
        )
    }

    fn apply(live: &mut LiveLayout, tree: &ContainerIn, change: &GraphChange) {
        let g = graph_of(tree);
        let changes = layout_changes(live, &g, is_structural(change).then_some(tree), change);
        live.apply(&changes).expect("the rules take the batch");
    }

    #[test]
    fn layout_changes_follow_adds_moves_deletes_and_sizes() {
        let before = city();
        let mut live = LiveLayout::from_layout(atlas_layout::survey(&before), &before).unwrap();
        let kept: Vec<_> = (3..=6).map(|i| *live.plot(id(i)).unwrap()).collect();

        // f1 deleted, f2 moved to b, a new file in a, a new folder c with
        // a file of its own and f7 moved into it.
        let mut after = city();
        after.children[0].files.retain(|f| f.id.0 > 2);
        after.children[0].files.push(file(20, 40, "a/new.rs"));
        after.children[1].files.retain(|f| f.id.0 != 7);
        after.children[1].files.push(file(2, 20, "b/f2.rs"));
        after.children.push(folder(
            103,
            "c",
            vec![file(21, 10, "c/g.rs"), file(7, 20, "c/f7.rs")],
            vec![],
        ));
        let change = GraphChange {
            added: vec![id(20), id(21), id(103)],
            removed: vec![id(1)],
            updated: vec![id(2), id(7)],
            moved: vec![mv(2, "a/f2.rs", "b/f2.rs"), mv(7, "b/f7.rs", "c/f7.rs")],
            ..GraphChange::default()
        };
        let g = graph_of(&after);
        let changes = layout_changes(&live, &g, Some(&after), &change);
        assert!(changes.contains(&Change::Remove(id(1))));
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, Change::Add(f, p) if f.id == id(20) && *p == id(101)))
        );
        assert!(changes.iter().any(|c| matches!(c, Change::Rename { id: i, new_parent, .. } if *i == id(2) && *new_parent == id(102))));
        assert!(
            changes.iter().any(
                |c| matches!(c, Change::AddContainer(k, p) if k.id == id(103) && *p == id(100))
            )
        );
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, Change::Rename { id: i, .. } if *i == id(7))),
            "f7 goes with its new folder"
        );
        live.apply(&changes).unwrap();
        assert!(live.plot(id(1)).is_none());
        assert_eq!(live.plot(id(2)).unwrap().parent, id(102));
        assert_eq!(live.plot(id(7)).unwrap().parent, id(103));
        assert!(live.plot(id(20)).is_some() && live.plot(id(21)).is_some());
        // Files nothing touched keep their plot.
        for (i, p) in (3..=6).zip(kept) {
            assert_eq!(*live.plot(id(i)).unwrap(), p, "f{i} stayed");
        }

        // Rule 3: a file that grew a lot is measured again, nothing else.
        let mut grown = after.clone();
        grown.children[0]
            .files
            .iter_mut()
            .find(|f| f.id == id(3))
            .unwrap()
            .measure = Measure::Lines(5_000);
        let change = GraphChange {
            updated: vec![id(3)],
            size_changed: vec![(id(3), 20, 5_000)],
            ..GraphChange::default()
        };
        let g = graph_of(&grown);
        let changes = layout_changes(&live, &g, None, &change);
        assert_eq!(changes, vec![Change::Measure(id(3), Measure::Lines(5_000))]);
        let old = live.plot(id(3)).unwrap().bucket;
        apply(&mut live, &grown, &change);
        // It grows in place, or keeps its footprint until it can (rule 3,
        // decision 0030).
        assert!(
            live.plot(id(3)).unwrap().bucket != old || live.is_held(id(3)),
            "the bucket follows the size"
        );
    }

    #[test]
    fn deleting_a_folder_removes_its_district() {
        let before = city();
        let mut live = LiveLayout::from_layout(atlas_layout::survey(&before), &before).unwrap();
        assert!(live.container(id(102)).is_some());
        let mut after = city();
        after.children.retain(|c| c.id != id(102));
        let change = GraphChange {
            removed: vec![id(7), id(8), id(9), id(102)],
            ..GraphChange::default()
        };
        apply(&mut live, &after, &change);
        assert!(live.container(id(102)).is_none(), "the emptied folder goes");
        assert!(live.layout().containers.iter().all(|c| c.node != id(102)));
        assert_eq!(live.plot_count(), 6);
    }

    #[test]
    fn a_rename_in_place_keeps_the_plot() {
        let before = city();
        let mut live = LiveLayout::from_layout(atlas_layout::survey(&before), &before).unwrap();
        let at = *live.plot(id(4)).unwrap();
        let mut after = city();
        after.children[0]
            .files
            .iter_mut()
            .find(|f| f.id == id(4))
            .unwrap()
            .path = b"a/renamed.rs".to_vec();
        let change = GraphChange {
            updated: vec![id(4)],
            moved: vec![mv(4, "a/f4.rs", "a/renamed.rs")],
            ..GraphChange::default()
        };
        apply(&mut live, &after, &change);
        assert_eq!(*live.plot(id(4)).unwrap(), at);
    }
}

#[cfg(test)]
mod random {
    //! Random edits through the rules for change: every batch is taken, so
    //! the fallback that places the city again never runs (#141 sign-off).

    use std::collections::BTreeMap;

    use super::*;
    use atlas_core::{Lang, NodeFlags, RepoPath, Subkind};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    /// id -> (path, lines)
    type Files = BTreeMap<NodeId, (String, u32)>;

    fn graph(files: &Files) -> Graph {
        let mut rows = Vec::new();
        let mut m = Vec::new();
        for (&id, (path, lines)) in files {
            rows.push(atlas_graph::NodeRow {
                id,
                parent: None,
                kind: NodeKind::File,
                subkind: Subkind::from(FileKind::Source),
                name: path.clone(),
                path: RepoPath::try_from(path.as_str()).unwrap(),
                file: None,
                start_line: 0,
                end_line: 0,
                lang: Lang::Rust,
                flags: NodeFlags::EMPTY,
                content_hash: None,
            });
            m.push((id, MetricKey::Loc, f64::from(*lines)));
            m.push((id, MetricKey::FirstCommitTime, id.0 as f64 % 10_000.0));
        }
        let mut store = Store::in_memory().unwrap();
        store
            .write(|w| {
                w.upsert_nodes(&rows)?;
                w.set_metrics(&m)
            })
            .unwrap();
        Graph::load(&store, atlas_graph::Load::Structure).unwrap()
    }

    fn folder(r: &mut Rng) -> String {
        match r.below(4) {
            0 => format!("d{}", r.below(6)),
            1 => format!("d{}/e{}", r.below(6), r.below(3)),
            _ => format!("d{}", r.below(3)),
        }
    }

    #[test]
    fn random_edits_never_need_a_new_placement() {
        for seed in 1..=4u64 {
            let mut r = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut next = 1u64;
            let mut files = Files::new();
            for _ in 0..60 {
                let path = format!("{}/f{next}.rs", folder(&mut r));
                files.insert(NodeId(next), (path, 10 + r.below(300) as u32));
                next += 1;
            }
            let g = graph(&files);
            let tree = crate::repo::place::plan_tree(&g, "repo");
            let mut live = LiveLayout::from_layout(atlas_layout::survey(&tree), &tree).unwrap();
            for step in 0..150 {
                let mut change = GraphChange::default();
                for _ in 0..=r.below(4) {
                    let ids: Vec<NodeId> = files.keys().copied().collect();
                    let pick = ids[r.below(ids.len() as u64) as usize];
                    match r.below(5) {
                        0 => {
                            let id = NodeId(next);
                            next += 1;
                            let path = format!("{}/f{}.rs", folder(&mut r), id.0);
                            files.insert(id, (path, 5 + r.below(500) as u32));
                            change.added.push(id);
                        }
                        1 if files.len() > 10 && !change.added.contains(&pick) => {
                            files.remove(&pick);
                            change.removed.push(pick);
                        }
                        2 if !change.added.contains(&pick) && !change.removed.contains(&pick) => {
                            let (old, lines) = files[&pick].clone();
                            let path = format!("{}/f{}.rs", folder(&mut r), pick.0);
                            files.insert(pick, (path.clone(), lines));
                            if old != path {
                                change.updated.push(pick);
                                change.moved.push(Moved {
                                    id: pick,
                                    from: RepoPath::try_from(old.as_str()).unwrap(),
                                    to: RepoPath::try_from(path.as_str()).unwrap(),
                                });
                            }
                        }
                        _ if !change.added.contains(&pick) && !change.removed.contains(&pick) => {
                            let e = files.get_mut(&pick).unwrap();
                            let new = 1 + r.below(4_000) as u32;
                            if new != e.1 && !change.size_changed.iter().any(|s| s.0 == pick) {
                                change.size_changed.push((pick, e.1, new));
                                change.updated.push(pick);
                                e.1 = new;
                            }
                        }
                        _ => {}
                    }
                }
                change.updated.sort_unstable();
                change.updated.dedup();
                let g = graph(&files);
                let tree =
                    is_structural(&change).then(|| crate::repo::place::plan_tree(&g, "repo"));
                let batch = layout_changes(&live, &g, tree.as_ref(), &change);
                if let Err(e) = live.apply(&batch) {
                    panic!("seed {seed} step {step}: the rules refused {e}: {batch:?}");
                }
                for id in files.keys() {
                    assert!(
                        live.plot(*id).is_some(),
                        "seed {seed} step {step}: {id:?} has a plot"
                    );
                }
                assert_eq!(live.plot_count(), files.len(), "seed {seed} step {step}");
            }
        }
    }
}
