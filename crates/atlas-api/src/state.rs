//! The session state the interface mirrors (#124, SDD 18.8: "Rust is the
//! source of truth for selection, camera, lens, flow and index state").
//!
//! [`Snapshot`] is the whole mirrored state. Each [`ApiEvent`] other than
//! `hello` carries the new value of exactly one snapshot field, so the
//! interface's mirror is the snapshot with every later event applied in
//! `seq` order ([`Snapshot::apply`]; `ui/src/state/reduce.ts` is the same
//! function in TypeScript and a shared fixture keeps the two equal).

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::{ApiEvent, DiskChange, NodeId, NodeRef};

/// The state the interface mirrors (SDD 18.8: Rust is the source of truth).
/// `seq` is the sequence number of the last event already reflected in it:
/// the page drops any event whose `seq` is at or below it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub seq: u32,
    /// The open repository; `None` before one is opened.
    pub repo: Option<RepoInfo>,
    pub index: IndexState,
    pub selection: Option<NodeRef>,
    pub hover: Option<NodeRef>,
    /// The building the keyboard focus is on (#132): Tab puts it there and
    /// the arrow keys move it. Not the selection.
    pub focus: Option<NodeRef>,
    pub location: Location,
    pub camera: CameraSummary,
    pub lens: LensId,
    /// The time window of the windowed Git lenses (#558).
    pub time_window: TimeWindow,
    pub mode: MapMode,
    pub theme: Theme,
    /// Flights cut and direction arrows stand still (SDD 17.4).
    pub reduced_motion: bool,
    /// Low-power mode is on (#116): lower frame-rate cap, fewer effects.
    pub low_power: bool,
    /// The nodes the last change on disk touched (#141), so open panels
    /// can refresh.
    pub changed_files: ChangedFiles,
    /// Counts changes of the map's layout (plots added, removed or moved)
    /// since the app started; the minimap fetches again when it moves
    /// (#141).
    pub layout_generation: u32,
    /// Whether changes on disk reach the map (#141).
    pub live_updates: LiveUpdates,
    /// The connections of the open repository and their measures (#422).
    pub links: Links,
    /// Git history and blame of the open repository (#443).
    pub history: History,
    /// The last change on disk to a file open in the code panel (#142).
    pub disk_change: DiskChange,
    /// The part of the window the panels cover, in CSS pixels (#127). The
    /// camera frames the rest.
    pub insets: MapInsets,
    /// The wanted widths of the docked layout's columns (#128). Each
    /// docked webview has its own store, so what two of them must agree on
    /// lives here. Unused in overlay layout.
    pub docked: DockedSizes,
    /// Frames per second the map draws, measured over the last second.
    /// `None` unless the app started with `--show-frame-rate` (#136).
    pub frame_rate: Option<f32>,
    /// The first-launch drop target (#137): whether a drag is over the
    /// window, and the notice a refused drop leaves.
    pub drop: DropState,
    /// The files open in the code panel with unsaved edits (#144), sorted,
    /// at most [`MAX_UNSAVED`]. The scene can mark their buildings.
    pub unsaved: Vec<NodeId>,
    /// Counts the times the window was asked to close while files had
    /// unsaved edits (#144). The page that holds the code panel asks the
    /// user, then answers with `confirm_close`.
    pub close_request: u32,
    /// What is lit on the map (#348): a set of files keeps its lens colour
    /// and everything else dims. `None` when nothing is.
    pub highlight: Option<Highlight>,
    /// The last request to show code at a line (#528): every webview's
    /// inspector opens the code panel on `file` and scrolls to `line` when
    /// `seq` moves. `None` until the first request.
    pub code_request: Option<CodeRequest>,
    /// The focus (#536, SDD 6.5): a selection lights its connections and
    /// dims the rest, and the Possible toggle that goes with it.
    pub focus_links: FocusLinks,
}

/// A request to show a file's code at a line (#528), made by `show_code`.
/// The docked layout's search rail and inspector are separate webviews, so
/// the request lives in the shared session state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodeRequest {
    /// The node the request named: a file, or a symbol of `file`.
    pub node: NodeId,
    /// The file to open.
    pub file: NodeRef,
    /// The line to scroll to, counted from 1.
    pub line: u32,
    /// Rises with every request, so the same line asked twice opens again.
    pub seq: u32,
}

/// The focus (#536, SDD 6.5): selecting anything lights what it uses and
/// what uses it, with exact ribbons to them, and dims the rest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FocusLinks {
    /// Possible connections are lit and drawn too (off by default, SDD
    /// 6.2); `set_focus_possible` turns it on and off.
    pub include_possible: bool,
    /// What the focus lights now; `None` when nothing is selected, the
    /// connections are not found yet, or another set (search, a tool) was
    /// lit after the selection.
    pub lit: Option<FocusLit>,
}

/// What one focus lights (#536). Counts are files at file grain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FocusLit {
    /// The node in focus (the selection).
    pub node: NodeId,
    /// Files the focus uses (edges out of it).
    pub uses: u32,
    /// Files that use the focus (edges into it).
    pub used_by: u32,
    /// Ribbons drawn, at most 150.
    pub ribbons: u32,
    /// Over 150: weaker connections were grouped by the far end's
    /// container.
    pub grouped: bool,
    /// The connections are a symbol's own, read from the index; `false`
    /// while a symbol's file stands in for it, and for every other node.
    pub symbol: bool,
}

/// The most nodes one `set_highlight` may name (#348): more than the
/// largest city has files (SDD 19). The page sends them as a binary body,
/// eight bytes per id, little-endian.
pub const MAX_HIGHLIGHT_NODES: usize = 2_000_000;
/// The most characters of a highlight's label kept.
pub const MAX_HIGHLIGHT_LABEL: usize = 200;

/// What is lit on the map (#348): the legend's first line, "Search:
/// database (topic). Lit: 38 files in 3 districts."
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    /// The request's label. Repository text may be in it: insert as text.
    pub label: String,
    /// Files lit on the map.
    pub lit: u32,
    /// Districts with at least one lit file.
    pub districts: u32,
    /// Nodes of the request that light nothing: not in the index, or not a
    /// file or symbol.
    pub not_on_map: u32,
    /// Changes whenever the lit files do (a new request, or a change on
    /// disk): the minimap fetches `get_highlight_marks` again.
    pub generation: u32,
}

/// What the drop target shows (#137, SDD 17.3). The page never receives a
/// path: Rust takes the dropped folder itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DropState {
    /// Something is being dragged over the window: highlight the target.
    pub hover: bool,
    /// Why the last drop opened nothing; `None` until one was refused.
    pub notice: Option<DropNotice>,
    /// Counts refused drops, so the same notice twice is two values.
    pub notice_count: u32,
}

/// Why a drop opened nothing (#137).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DropNotice {
    /// More than one thing was dropped.
    Several,
    /// Not a folder or a file Atlas can open the folder of.
    NotAFolder,
    /// The folder could not be read.
    Unreadable,
}

/// The most files the unsaved list holds: the code panel has 20 tabs
/// (SDD 13.1).
pub const MAX_UNSAVED: usize = 20;

/// How far the panels reach into the map from each window edge, in CSS
/// pixels (#127, SDD 17.6). The camera treats the rectangle left over as
/// the view. Whole pixels: the page sends rounded values, and a fraction
/// would only make the camera chase sub-pixel noise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MapInsets {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

/// The wanted widths of the docked layout's two columns, in CSS pixels
/// (#128): the left one holds the tool rail and, while a tool is open, its
/// panel; the right one holds the inspector, zero when it is collapsed.
/// The window gives way when it is too narrow for them, so the columns can
/// be drawn narrower than this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DockedSizes {
    pub left: u32,
    pub right: u32,
}

impl Default for DockedSizes {
    /// The rail alone and the inspector at its 420 px (SDD 17.1).
    fn default() -> Self {
        Self {
            left: 72,
            right: 420,
        }
    }
}

/// The nodes one change on disk touched (#141). `generation` counts the
/// changes since the app started, so the same nodes changing twice is two
/// values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFiles {
    pub generation: u32,
    /// At most 100 nodes, sorted: the files, units and modules the change
    /// named (added, removed, updated or resized). Containers of a changed
    /// file are named only when they changed themselves.
    pub nodes: Vec<NodeId>,
    /// The change touched more nodes than `nodes` lists: refresh anyway.
    pub more: bool,
}

/// Where the connections of the open repository are (#422, SDD 17.3
/// "buildings, then connections").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LinksPhase {
    /// No repository is open, or its connections are not loaded yet.
    #[default]
    Off,
    /// The resolve stage of an index run is finding them.
    Resolving,
    /// Loaded and current with the files on disk.
    Ready,
    /// A change on disk is being followed: some connections may still be
    /// as they were before it.
    Updating,
}

/// The connections of the open repository (#422). `generation` counts the
/// changes of connections since the app started, so panels that show
/// connections refresh when it moves; `nodes` is shaped like
/// [`ChangedFiles::nodes`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Links {
    pub phase: LinksPhase,
    /// Reach, fan-in, fan-out, cycle size, hubs and unused marks were
    /// computed from the connections as they are. False while they wait to
    /// be measured again after a change: values based on them are marked
    /// "updating".
    pub measures_current: bool,
    pub generation: u32,
    /// At most 100 files, sorted, whose outgoing or incoming connections
    /// changed last.
    pub nodes: Vec<NodeId>,
    /// The change touched more files than `nodes` lists: refresh anyway.
    pub more: bool,
    /// The SCIP index the connections come from where it covers a file
    /// (#457); `None` when none is given.
    pub scip: Option<ScipStatus>,
}

/// Where the SCIP index of the open repository stands (#457).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ScipPhase {
    /// Being read and checked against the files.
    #[default]
    Reading,
    /// Its connections are being written.
    Importing,
    /// The files it covers have its connections.
    Used,
    /// Not used: `reason` says why.
    Refused,
    /// A change to a manifest or to many files replaced every connection
    /// it gave with the resolver's; it is read again at the next open.
    Dropped,
}

/// A SCIP index file given for the open repository (#457): documents used
/// give `Exact` connections, the others keep those found by static
/// analysis.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScipStatus {
    pub phase: ScipPhase,
    /// The index file's name, without its folder.
    pub file: String,
    /// Documents in the index.
    pub documents: u32,
    /// Documents whose connections are used.
    pub used: u32,
    /// Documents read and checked that gave no exact connection.
    pub empty: u32,
    /// Documents skipped because their file changed since the index was
    /// made.
    pub stale: u32,
    /// Why the index is not used.
    pub reason: Option<String>,
    /// Files changed since the index was read: their connections are the
    /// resolver's again.
    pub replaced: u32,
}

/// Where the git history of the open repository is (#443, SDD 17.3): read
/// in the background after the city and its connections are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HistoryPhase {
    /// No repository is open, or history is not read in this session.
    #[default]
    Off,
    /// Commits are being read.
    Reading,
    /// Commit counts, last changes, authors and changes-with are stored;
    /// blame (lines per author) is still being read.
    Blaming,
    /// Everything is stored.
    Ready,
    /// The folder has no git history to read.
    NoGit,
    /// Reading the history failed; the details are in the log.
    Failed,
}

/// The git history of the open repository (#443). Author names never travel
/// here: only counts. `generation` counts the times history data in the map's
/// graph changed since the app started, so lenses and panels that show it
/// refresh when it moves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub phase: HistoryPhase,
    /// Commits read so far (all of them once the phase is past Reading; 0
    /// when a warm open found the stored history current).
    pub commits: u32,
    /// Files blamed so far, and files to blame; 0 until blame starts.
    pub blame_done: u32,
    pub blame_total: u32,
    /// False when the history is shallow or partial: "needs git history"
    /// (SDD 17.3). Only meaningful from `Blaming` on.
    pub complete: bool,
    /// Seconds since 1970 of the oldest commit read: "history goes back to
    /// DATE". `None` while unknown or when there is none.
    pub oldest_time: Option<f64>,
    pub generation: u32,
}

/// Whether the open repository follows the files on disk (#141).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LiveUpdates {
    /// Changes on disk reach the map. False before a repository is ready.
    pub on: bool,
    /// Why they do not, when they could not start (for example the
    /// system's limit on watched folders). Shown to the user only.
    pub reason: Option<String>,
}

impl Snapshot {
    /// The snapshot after `event`. `hello` changes nothing; `seq` is the
    /// caller's to set.
    pub fn apply(&mut self, event: &ApiEvent) {
        match event {
            ApiEvent::Hello { .. } => {}
            ApiEvent::RepoChanged { repo } => self.repo = repo.clone(),
            ApiEvent::IndexChanged { index } => self.index = index.clone(),
            ApiEvent::SelectionChanged { selection } => self.selection = selection.clone(),
            ApiEvent::HoverChanged { hover } => self.hover = hover.clone(),
            ApiEvent::FocusChanged { focus } => self.focus = focus.clone(),
            ApiEvent::LocationChanged { location } => self.location = (**location).clone(),
            ApiEvent::CameraChanged { camera } => self.camera = *camera,
            ApiEvent::LensChanged { lens } => self.lens = *lens,
            ApiEvent::TimeWindowChanged { time_window } => self.time_window = *time_window,
            ApiEvent::ModeChanged { mode } => self.mode = *mode,
            ApiEvent::ThemeChanged { theme } => self.theme = *theme,
            ApiEvent::ReducedMotionChanged { reduced_motion } => {
                self.reduced_motion = *reduced_motion;
            }
            ApiEvent::LowPowerChanged { low_power } => self.low_power = *low_power,
            ApiEvent::InsetsChanged { insets } => self.insets = *insets,
            ApiEvent::DockedSizesChanged { docked } => self.docked = *docked,
            ApiEvent::FilesChanged { changed_files } => self.changed_files = changed_files.clone(),
            ApiEvent::LayoutChanged { layout_generation } => {
                self.layout_generation = *layout_generation;
            }
            ApiEvent::LiveUpdatesChanged { live_updates } => {
                self.live_updates = live_updates.clone();
            }
            ApiEvent::LinksChanged { links } => self.links = links.clone(),
            ApiEvent::HistoryChanged { history } => self.history = history.clone(),
            ApiEvent::FileChangedOnDisk { disk_change } => {
                self.disk_change = disk_change.clone();
            }
            ApiEvent::FrameStats { fps } => self.frame_rate = *fps,
            ApiEvent::DropChanged { drop } => self.drop = drop.clone(),
            ApiEvent::UnsavedChanged { unsaved } => self.unsaved = unsaved.clone(),
            ApiEvent::CloseRequested { close_request } => self.close_request = *close_request,
            ApiEvent::HighlightChanged { highlight } => self.highlight = highlight.clone(),
            ApiEvent::CodeRequested { code_request } => self.code_request = code_request.clone(),
            ApiEvent::FocusLinksChanged { focus_links } => self.focus_links = focus_links.clone(),
        }
    }
}

/// The open repository as the interface names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RepoInfo {
    /// The repository's folder name. Repository text: insert as text.
    pub name: String,
    /// The checked-out branch; `None` for a detached head or no Git.
    pub branch: Option<String>,
    /// The short commit id (seven hex digits) when `HEAD` is detached, where
    /// the branch would go; `None` on a branch or with no Git (#587).
    #[serde(default)]
    pub detached_at: Option<String>,
    /// How the page names where the repository is, as the user opened it.
    /// Never written to logs or reports (it can hold the user's home).
    pub root_label: String,
    /// The zoom levels this project has, coarse to fine (SDD 4.2: small
    /// projects skip the coarse ones). All five until the city is laid out.
    pub levels: Vec<ZoomLevel>,
    /// Whether the folder is a Git repository and how much history it has
    /// (SDD 17.3 "Not a git repo", "Shallow clone", #136).
    pub git: GitState,
}

impl RepoInfo {
    /// All five zoom levels, coarse to fine.
    #[must_use]
    pub fn all_levels() -> Vec<ZoomLevel> {
        vec![
            ZoomLevel::Systems,
            ZoomLevel::Modules,
            ZoomLevel::Files,
            ZoomLevel::Symbols,
            ZoomLevel::Code,
        ]
    }
}

/// What Atlas found when it looked for Git history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GitState {
    /// Not a Git repository, or Git could not be read.
    #[default]
    None,
    /// A shallow clone: history is cut off.
    Shallow,
    /// A Git repository with its full history.
    Full,
}

/// Where indexing is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum IndexPhase {
    /// No repository is open.
    #[default]
    NoRepo,
    /// The first index of the open repository is running.
    Indexing,
    /// The index is complete and current.
    Ready,
    /// A change on disk is being indexed; the map stays usable.
    Updating,
    /// Indexing stopped; see [`IndexState::error`].
    Error,
}

/// The stage of an index run, as SDD 18.2 numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum IndexStage {
    Walk,
    Place,
    Parse,
    Resolve,
    Adapt,
    History,
    Measure,
    Import,
}

/// Why indexing stopped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IndexError {
    /// For people, not for matching on.
    pub message: String,
    /// The log file that holds the details, as the app names it on this
    /// machine (SDD 17.3 "Index error": the error and the log path). Shown
    /// to the user only; never written to reports.
    pub log_path: Option<String>,
}

/// Index progress. Filled by the index pipeline (#125).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct IndexState {
    pub phase: IndexPhase,
    pub stage: Option<IndexStage>,
    /// Items done in the current stage.
    pub done: u32,
    /// Items in the current stage, when known.
    pub total: Option<u32>,
    /// Files that parsed with errors so far.
    pub parse_problems: u32,
    pub error: Option<IndexError>,
}

/// The five zoom levels of the map (SDD 4.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ZoomLevel {
    #[default]
    Systems,
    Modules,
    Files,
    Symbols,
    Code,
}

/// Where the camera is, as the breadcrumb names it: the zoom level and the
/// containers at the centre of the view, outermost first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub level: ZoomLevel,
    pub unit: Option<NodeRef>,
    pub module: Option<NodeRef>,
    pub file: Option<NodeRef>,
    pub symbol: Option<NodeRef>,
}

/// The camera as the interface needs it (a minimap, a compass), not the
/// full camera: ground positions in grid cells, angles in radians.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CameraSummary {
    /// The ground point at the centre of the view.
    pub centre: [f64; 2],
    /// Compass direction the camera faces, clockwise from north.
    pub heading: f64,
    /// Away from looking straight down (0 is a plan view).
    pub tilt: f64,
    /// The view's footprint on the ground, for the minimap: the ground under
    /// the bottom-left, bottom-right, top-right and top-left screen corners.
    /// A corner above the horizon is cut off at a finite distance.
    pub frame: [[f64; 2]; 4],
}

/// A lens: what the map's colour and height show (SDD 9). The lens table
/// is `atlas_scene::lens::defs`; a new lens adds its variant here too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LensId {
    #[default]
    Structure,
    Size,
    Dependencies,
    Cycles,
    Unused,
    /// Commits and lines changed in the time window (#558).
    Churn,
    /// Time since the last change and since creation (#558).
    Age,
    /// Who has the most lines by blame, and how many authors (#558).
    Owners,
    /// Share of lines by one person, and lines at risk (#558).
    KnowledgeRisk,
    Complexity,
    Language,
    PublicApi,
    /// Values from a file the user loads (#561).
    Custom,
}

/// The time window of the windowed Git lenses (SDD 9 "Time window", #558):
/// Churn counts the commits inside it. The legend switches it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TimeWindow {
    Days30,
    #[default]
    Days90,
    Days365,
    All,
}

/// The map seen in perspective or as a flat plan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
pub enum MapMode {
    #[default]
    #[serde(rename = "3d")]
    ThreeD,
    #[serde(rename = "2d")]
    TwoD,
}

/// The colour theme of the map and panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    Night,
    Blueprint,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeKind;
    use serde_json::json;

    fn node(n: u64) -> NodeRef {
        NodeRef {
            id: NodeId::from(atlas_core::NodeId(n)),
            kind: NodeKind::File,
            name: format!("f{n}.rs"),
            path: Some(format!("src/f{n}.rs")),
        }
    }

    #[test]
    fn default_snapshot_shape() {
        let v = serde_json::to_value(Snapshot::default()).unwrap();
        assert_eq!(
            v,
            json!({
                "seq": 0,
                "repo": null,
                "index": {"phase": "noRepo", "stage": null, "done": 0, "total": null,
                          "parseProblems": 0, "error": null},
                "selection": null,
                "hover": null,
                "focus": null,
                "location": {"level": "systems", "unit": null, "module": null,
                             "file": null, "symbol": null},
                "camera": {"centre": [0.0, 0.0], "heading": 0.0, "tilt": 0.0,
                           "frame": [[0.0, 0.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]]},
                "lens": "structure",
                "timeWindow": "days90",
                "mode": "3d",
                "theme": "night",
                "reducedMotion": false,
                "lowPower": false,
                "changedFiles": {"generation": 0, "nodes": [], "more": false},
                "layoutGeneration": 0,
                "liveUpdates": {"on": false, "reason": null},
                "links": {"phase": "off", "measuresCurrent": false, "generation": 0,
                          "nodes": [], "more": false, "scip": null},
                "history": {"phase": "off", "commits": 0, "blameDone": 0, "blameTotal": 0,
                            "complete": false, "oldestTime": null, "generation": 0},
                "diskChange": {"generation": 0, "node": null, "diskHash": null, "deleted": false},
                "insets": {"left": 0, "top": 0, "right": 0, "bottom": 0},
                "docked": {"left": 72, "right": 420},
                "frameRate": null,
                "drop": {"hover": false, "notice": null, "noticeCount": 0},
                "unsaved": [],
                "closeRequest": 0,
                "highlight": null,
                "codeRequest": null,
                "focusLinks": {"includePossible": false, "lit": null}
            })
        );
        assert_eq!(
            serde_json::from_value::<Snapshot>(v).unwrap(),
            Snapshot::default()
        );
    }

    #[test]
    fn event_shapes() {
        let cases = [
            (
                ApiEvent::ModeChanged {
                    mode: MapMode::TwoD,
                },
                json!({"type": "modeChanged", "mode": "2d"}),
            ),
            (
                ApiEvent::LowPowerChanged { low_power: true },
                json!({"type": "lowPowerChanged", "lowPower": true}),
            ),
            (
                ApiEvent::LayoutChanged {
                    layout_generation: 3,
                },
                json!({"type": "layoutChanged", "layoutGeneration": 3}),
            ),
            (
                ApiEvent::FilesChanged {
                    changed_files: ChangedFiles {
                        generation: 2,
                        nodes: vec![],
                        more: true,
                    },
                },
                json!({"type": "filesChanged",
                       "changedFiles": {"generation": 2, "nodes": [], "more": true}}),
            ),
            (
                ApiEvent::LiveUpdatesChanged {
                    live_updates: LiveUpdates {
                        on: true,
                        reason: None,
                    },
                },
                json!({"type": "liveUpdatesChanged",
                       "liveUpdates": {"on": true, "reason": null}}),
            ),
            (
                ApiEvent::FileChangedOnDisk {
                    disk_change: DiskChange {
                        generation: 4,
                        node: Some(NodeId::from(atlas_core::NodeId(9))),
                        disk_hash: None,
                        deleted: true,
                    },
                },
                json!({"type": "fileChangedOnDisk",
                       "diskChange": {"generation": 4, "node": "0000000000000009",
                                      "diskHash": null, "deleted": true}}),
            ),
            (
                ApiEvent::FrameStats { fps: Some(60.0) },
                json!({"type": "frameStats", "fps": 60.0}),
            ),
            (
                ApiEvent::LinksChanged {
                    links: Links {
                        phase: LinksPhase::Updating,
                        measures_current: true,
                        generation: 5,
                        nodes: vec![NodeId::from(atlas_core::NodeId(10))],
                        more: false,
                        scip: Some(ScipStatus {
                            phase: ScipPhase::Used,
                            file: "index.scip".into(),
                            documents: 3,
                            used: 2,
                            empty: 0,
                            stale: 1,
                            reason: None,
                            replaced: 0,
                        }),
                    },
                },
                json!({"type": "linksChanged",
                       "links": {"phase": "updating", "measuresCurrent": true, "generation": 5,
                                 "nodes": ["000000000000000a"], "more": false,
                                 "scip": {"phase": "used", "file": "index.scip", "documents": 3,
                                          "used": 2, "empty": 0, "stale": 1, "reason": null,
                                          "replaced": 0}}}),
            ),
            (
                ApiEvent::HistoryChanged {
                    history: History {
                        phase: HistoryPhase::Blaming,
                        commits: 120,
                        blame_done: 30,
                        blame_total: 90,
                        complete: false,
                        oldest_time: Some(1_700_000_000.0),
                        generation: 2,
                    },
                },
                json!({"type": "historyChanged",
                       "history": {"phase": "blaming", "commits": 120, "blameDone": 30,
                                   "blameTotal": 90, "complete": false,
                                   "oldestTime": 1_700_000_000.0, "generation": 2}}),
            ),
            (
                ApiEvent::DropChanged {
                    drop: DropState {
                        hover: true,
                        notice: Some(DropNotice::Several),
                        notice_count: 2,
                    },
                },
                json!({"type": "dropChanged",
                       "drop": {"hover": true, "notice": "several", "noticeCount": 2}}),
            ),
            (
                ApiEvent::SelectionChanged { selection: None },
                json!({"type": "selectionChanged", "selection": null}),
            ),
            (
                ApiEvent::FocusChanged { focus: None },
                json!({"type": "focusChanged", "focus": null}),
            ),
            (
                ApiEvent::IndexChanged {
                    index: IndexState {
                        phase: IndexPhase::Indexing,
                        stage: Some(IndexStage::Parse),
                        done: 3,
                        total: Some(9),
                        parse_problems: 1,
                        error: None,
                    },
                },
                json!({"type": "indexChanged", "index": {"phase": "indexing", "stage": "parse",
                       "done": 3, "total": 9, "parseProblems": 1, "error": null}}),
            ),
        ];
        for (event, wire) in cases {
            assert_eq!(serde_json::to_value(&event).unwrap(), wire);
            assert_eq!(serde_json::from_value::<ApiEvent>(wire).unwrap(), event);
        }
    }

    #[test]
    fn apply_sets_exactly_one_field() {
        let events = [
            ApiEvent::RepoChanged {
                repo: Some(RepoInfo {
                    name: "atlas".into(),
                    branch: Some("main".into()),
                    detached_at: None,
                    root_label: "~/atlas".into(),
                    levels: RepoInfo::all_levels(),
                    git: GitState::Full,
                }),
            },
            ApiEvent::IndexChanged {
                index: IndexState {
                    phase: IndexPhase::Ready,
                    ..IndexState::default()
                },
            },
            ApiEvent::SelectionChanged {
                selection: Some(node(1)),
            },
            ApiEvent::HoverChanged {
                hover: Some(node(2)),
            },
            ApiEvent::FocusChanged {
                focus: Some(node(4)),
            },
            ApiEvent::LocationChanged {
                location: Box::new(Location {
                    level: ZoomLevel::Files,
                    file: Some(node(3)),
                    ..Location::default()
                }),
            },
            ApiEvent::CameraChanged {
                camera: CameraSummary {
                    centre: [1.0, 2.0],
                    ..CameraSummary::default()
                },
            },
            ApiEvent::LensChanged { lens: LensId::Size },
            ApiEvent::TimeWindowChanged {
                time_window: TimeWindow::All,
            },
            ApiEvent::ModeChanged {
                mode: MapMode::TwoD,
            },
            ApiEvent::ThemeChanged {
                theme: Theme::Blueprint,
            },
            ApiEvent::ReducedMotionChanged {
                reduced_motion: true,
            },
            ApiEvent::LowPowerChanged { low_power: true },
            ApiEvent::FilesChanged {
                changed_files: ChangedFiles {
                    generation: 1,
                    nodes: vec![node(4).id],
                    more: true,
                },
            },
            ApiEvent::LayoutChanged {
                layout_generation: 2,
            },
            ApiEvent::LiveUpdatesChanged {
                live_updates: LiveUpdates {
                    on: false,
                    reason: Some("no watch".into()),
                },
            },
            ApiEvent::FrameStats { fps: Some(59.5) },
            ApiEvent::LinksChanged {
                links: Links {
                    phase: LinksPhase::Ready,
                    ..Links::default()
                },
            },
            ApiEvent::HistoryChanged {
                history: History {
                    phase: HistoryPhase::Ready,
                    ..History::default()
                },
            },
            ApiEvent::DropChanged {
                drop: DropState {
                    hover: true,
                    ..DropState::default()
                },
            },
            ApiEvent::HighlightChanged {
                highlight: Some(Highlight {
                    label: "Search: db".into(),
                    lit: 3,
                    districts: 1,
                    not_on_map: 0,
                    generation: 1,
                }),
            },
            ApiEvent::CodeRequested {
                code_request: Some(CodeRequest {
                    node: node(1).id,
                    file: node(1),
                    line: 12,
                    seq: 1,
                }),
            },
            ApiEvent::FocusLinksChanged {
                focus_links: FocusLinks {
                    include_possible: true,
                    lit: None,
                },
            },
        ];
        let base = serde_json::to_value(Snapshot::default()).unwrap();
        for event in &events {
            let mut s = Snapshot::default();
            s.apply(event);
            let after = serde_json::to_value(&s).unwrap();
            let changed: Vec<_> = base
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, v)| after[k.as_str()] != **v)
                .map(|(k, _)| k.clone())
                .collect();
            assert_eq!(changed.len(), 1, "{event:?} changed {changed:?}");
        }
        let mut s = Snapshot::default();
        s.apply(&ApiEvent::Hello { seq: 9 });
        assert_eq!(s, Snapshot::default());
    }
}
