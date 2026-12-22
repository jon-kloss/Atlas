//! Every command and event the Atlas interface can use, as typed Rust
//! (SDD 18.1, 18.8). TypeScript bindings are generated from these types into
//! `ui/src/api/bindings.ts`; the interface reaches Rust only through them
//! (SDD 20).
//!
//! This crate has no Tauri or other desktop-only dependency, so it compiles
//! to WebAssembly: the snapshot viewer will implement [`Backend`] there.
//!
//! # Rules for every API type
//!
//! - No 64-bit integer is ever exported as a JavaScript number: a number
//!   cannot hold every `u64`. Ids travel as strings ([`NodeId`]); counters
//!   that fit use `u32`. The TypeScript exporter refuses `u64`/`i64`, and
//!   the bindings are exported without the option that would allow them.
//! - Field names and enum values are `camelCase` on the wire.
//! - Repository text (paths, names, code) is data; the interface inserts it
//!   as text, never as HTML (SDD 20).
//! - Events stay small (well under 8 KiB of JSON): larger channel messages
//!   take a second IPC round trip. Large payloads travel as binary (#122).
//!
//! # When a command must use a frame
//!
//! A command whose answer can exceed **200 rows or 8 KB**, or that carries
//! file text, answers with a binary [`frame`] instead of JSON; so does a
//! command that receives such a payload from the page. Everything else
//! stays JSON. Pick a [`frame::FrameKind`] (`Bytes` for text and opaque
//! data, `NodeList` for long lists of nodes; add a kind for a new shape),
//! return the encoded frame from an `async` command as
//! `tauri::ipc::Response`, and add a hand-written wrapper to
//! `ui/src/api/binary.ts` (tauri-specta cannot describe raw bytes). The
//! command is listed in `BINARY_COMMANDS` in `atlas-app/src/api/binary.rs`,
//! not in `collect_commands!`. A frame is one message: no chunking, no
//! compression. The page decodes it with `ui/src/api/frame.ts`; keep the
//! decoded text only as long as it is needed, since the webview's memory
//! counts against SDD 19.
//!
//! # Editor offsets
//!
//! Every highlight span (`frame::SpansMeta`, story #140) is in *editor
//! offsets*: UTF-16 code units counted from the start of the text exactly as
//! the editor holds it (the unit CodeMirror 6 uses). A character outside the
//! Basic Multilingual Plane is two units. The highlighter takes that text as
//! given; the line endings the editor holds are defined by the file-reading
//! command.
//!
//! Spans come from their own request and may arrive after the file text: the
//! editor shows the text first and colours it when the spans land. A newer
//! highlight request stops an older one (its frame then has `skipped` set).
//!
//! # Adding a command
//!
//! 1. Put its request and response types in this crate (derive `Serialize`,
//!    `Deserialize` and `specta::Type`).
//! 2. Add a method to [`Backend`] that returns `Result<T, ApiError>`.
//! 3. Add an `async` `#[tauri::command]` wrapper, generic over
//!    `R: tauri::Runtime`, in `crates/atlas-app/src/api/mod.rs`, and list it
//!    in `collect_commands!` and `API_COMMANDS` there.
//! 4. Regenerate the bindings with
//!    `cargo run -p atlas-app --example export-bindings` and commit
//!    `ui/src/api/bindings.ts`. The test `crates/atlas-app/tests/bindings.rs`
//!    fails while the committed file is stale.
//!
//! # Adding an event
//!
//! 1. Add a variant to [`ApiEvent`] with named fields.
//! 2. Publish it from `atlas-app` with `EventHub::publish`; the hub stamps
//!    the sequence number and sends it to every subscribed webview.
//! 3. Regenerate and commit the bindings as above.

pub mod briefing;
pub mod export;
pub mod file;
pub mod frame;
pub mod history;
pub mod lens;
pub mod links;
pub mod overview;
pub mod search;

use std::fmt;

use serde::{Deserialize, Serialize};
use specta::Type;

mod state;

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorChoice {
    pub id: String,
    pub name: String,
    pub detected: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorOptions {
    pub choices: Vec<EditorChoice>,
    pub selected: String,
    pub configured: bool,
    pub overridden: bool,
    pub arguments: Vec<String>,
}

pub use file::{DiskChange, Encoding, LineEnding, ReadOnlyReason, SaveOutcome};
pub use lens::{
    CustomLensLoaded, HeightRange, LegendClass, LegendEntry, LensHistory, LensInfo, LensScale,
    MAX_LEGEND_ENTRIES,
};
pub use state::{
    CameraSummary, ChangedFiles, CodeRequest, DockedSizes, DropNotice, DropState, FocusLinks,
    FocusLit, GitState, Highlight, History, HistoryPhase, IndexError, IndexPhase, IndexStage,
    IndexState, LensId, Links, LinksPhase, LiveUpdates, Location, MAX_HIGHLIGHT_LABEL,
    MAX_HIGHLIGHT_NODES, MAX_UNSAVED, MapInsets, MapMode, RepoInfo, ScipPhase, ScipStatus,
    Snapshot, Theme, TimeWindow, ZoomLevel,
};

/// A node id (SDD 5.1) as 16 lowercase hex digits.
///
/// The 64-bit id cannot be a JavaScript number, so the API carries it as a
/// string. Convert with `From<atlas_core::NodeId>` and [`NodeId::parse`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Type)]
#[serde(transparent)]
pub struct NodeId(pub String);

impl NodeId {
    /// The core id this string names. Refuses anything but exactly 16
    /// lowercase hex digits, so each id has one spelling.
    pub fn parse(&self) -> Result<atlas_core::NodeId, ApiError> {
        // The core parser accepts exactly the form its `Display` writes.
        self.0
            .parse()
            .map_err(|_| ApiError::new(ErrorCode::NotFound, "a node id is 16 lowercase hex digits"))
    }
}

impl From<atlas_core::NodeId> for NodeId {
    fn from(id: atlas_core::NodeId) -> Self {
        NodeId(format!("{:016x}", id.0))
    }
}

impl TryFrom<&NodeId> for atlas_core::NodeId {
    type Error = ApiError;

    fn try_from(id: &NodeId) -> Result<Self, ApiError> {
        id.parse()
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a node is (SDD 5.1). Mirrors `atlas_core::NodeKind`; the conversions
/// match exhaustively, so a new core kind does not compile until it is here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    Region,
    Unit,
    Module,
    File,
    Symbol,
    Entry,
    External,
    Resource,
}

impl From<atlas_core::NodeKind> for NodeKind {
    fn from(k: atlas_core::NodeKind) -> Self {
        use atlas_core::NodeKind as C;
        match k {
            C::Region => NodeKind::Region,
            C::Unit => NodeKind::Unit,
            C::Module => NodeKind::Module,
            C::File => NodeKind::File,
            C::Symbol => NodeKind::Symbol,
            C::Entry => NodeKind::Entry,
            C::External => NodeKind::External,
            C::Resource => NodeKind::Resource,
        }
    }
}

impl From<NodeKind> for atlas_core::NodeKind {
    fn from(k: NodeKind) -> Self {
        use atlas_core::NodeKind as C;
        match k {
            NodeKind::Region => C::Region,
            NodeKind::Unit => C::Unit,
            NodeKind::Module => C::Module,
            NodeKind::File => C::File,
            NodeKind::Symbol => C::Symbol,
            NodeKind::Entry => C::Entry,
            NodeKind::External => C::External,
            NodeKind::Resource => C::Resource,
        }
    }
}

/// One remembered repository (#137). The page refers to it by `id`: no
/// path string goes back to Rust.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentEntry {
    /// Stable for the entry's life in the list.
    pub id: u32,
    /// The folder's name. Repository text: insert as text.
    pub name: String,
    /// The folder's path for people, with the home folder as `~`.
    pub display_path: String,
    /// The folder is still there. A missing one is shown disabled.
    pub exists: bool,
}

/// A node as the interface names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NodeRef {
    pub id: NodeId,
    pub kind: NodeKind,
    /// Display name. Repository text: insert as text, never as HTML.
    pub name: String,
    /// Repository-relative path, when the node has one.
    pub path: Option<String>,
}

/// Where `fly_to` goes: a node, and optionally the zoom level to arrive
/// at. Without a level, a unit arrives at Modules, a module at Files, a file
/// (or a symbol, by its file) at Symbols.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NavTarget {
    pub node: NodeId,
    pub level: Option<ZoomLevel>,
}

/// Why a command failed. A closed set: the interface can switch on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    /// The node, file or other thing asked for does not exist.
    NotFound,
    /// No repository is open.
    NoRepository,
    /// The backend cannot take this now; try again later.
    Busy,
    /// The request is not allowed.
    Refused,
    /// A fault in Atlas itself.
    Internal,
}

/// The error every command returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: ErrorCode,
    /// For people, not for matching on.
    pub message: String,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ApiError {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

/// Every event Rust sends to the interface. Tagged by `type` on the wire.
/// Every variant but `hello` carries the new value of exactly one
/// [`Snapshot`] field ([`Snapshot::apply`]) and is sent only when that value
/// changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ApiEvent {
    /// Sent once to a webview right after it subscribes. `seq` is the
    /// sequence number of the snapshot `subscribe` returned.
    Hello {
        seq: u32,
    },
    RepoChanged {
        repo: Option<RepoInfo>,
    },
    IndexChanged {
        index: IndexState,
    },
    SelectionChanged {
        selection: Option<NodeRef>,
    },
    HoverChanged {
        hover: Option<NodeRef>,
    },
    /// The building with the keyboard focus on the map (#132), distinct
    /// from the selection, so the scene can draw the focus ring.
    FocusChanged {
        focus: Option<NodeRef>,
    },
    /// Boxed: five node references would make every event that large.
    LocationChanged {
        location: Box<Location>,
    },
    /// At most 30 a second, and none while the camera is still.
    CameraChanged {
        camera: CameraSummary,
    },
    LensChanged {
        lens: LensId,
    },
    /// The time window of the Git lenses changed (#558).
    TimeWindowChanged {
        time_window: TimeWindow,
    },
    ModeChanged {
        mode: MapMode,
    },
    ThemeChanged {
        theme: Theme,
    },
    ReducedMotionChanged {
        reduced_motion: bool,
    },
    LowPowerChanged {
        low_power: bool,
    },
    InsetsChanged {
        insets: MapInsets,
    },
    /// The docked columns' wanted widths changed (#128).
    DockedSizesChanged {
        docked: DockedSizes,
    },
    /// A change on disk reached the map and touched these nodes (#141).
    FilesChanged {
        changed_files: ChangedFiles,
    },
    /// Plots were added, removed or moved (#141).
    LayoutChanged {
        layout_generation: u32,
    },
    /// Live updates started, or stopped with a reason (#141).
    LiveUpdatesChanged {
        live_updates: LiveUpdates,
    },
    /// The connections of the open repository were found, changed, or
    /// their measures went stale or current again (#422).
    LinksChanged {
        links: Links,
    },
    /// The git history was read, or blame moved on (#443).
    HistoryChanged {
        history: History,
    },
    /// A file open in the code panel changed on disk, not by Atlas (#142).
    FileChangedOnDisk {
        disk_change: DiskChange,
    },
    /// The map's frame rate, at most once a second, and only when the app
    /// started with `--show-frame-rate` (#136). `None` clears it.
    FrameStats {
        fps: Option<f32>,
    },
    /// A drag entered or left the window, or a drop was refused (#137).
    DropChanged {
        drop: DropState,
    },
    /// The files with unsaved edits in the code panel changed (#144).
    UnsavedChanged {
        unsaved: Vec<NodeId>,
    },
    /// The window was asked to close while files had unsaved edits and
    /// stays open until the page answers with `confirm_close` (#144).
    CloseRequested {
        close_request: u32,
    },
    /// What is lit on the map changed (#348).
    HighlightChanged {
        highlight: Option<Highlight>,
    },
    /// Code was asked for at a line (#528); `codeRequest.seq` is new.
    CodeRequested {
        code_request: Option<CodeRequest>,
    },
    /// The focus lit something else, or the Possible toggle moved (#536).
    FocusLinksChanged {
        focus_links: FocusLinks,
    },
}

/// One event on a webview's stream. `seq` comes from one counter for the
/// whole run of the app and is never reused; a subscriber sees its events in
/// rising `seq` order. It can skip numbers (another webview's `hello` takes
/// one), so a gap is not a lost event. `u32` is a safe JavaScript number and does
/// not run out in any real session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub seq: u32,
    pub event: ApiEvent,
}

/// The commands, as plain Rust. The desktop app implements it behind Tauri
/// commands; the snapshot viewer will implement it in WebAssembly. One
/// method per command; transport-only commands (`subscribe`, which takes a
/// Tauri channel) live in the app.
///
/// The commands that set state return once the state has changed; the
/// change reaches the interface as an event, never as the reply.
pub trait Backend: Send + Sync {
    /// The current state the interface mirrors.
    fn get_snapshot(&self) -> Result<Snapshot, ApiError>;
    fn editor_options(&self) -> Result<EditorOptions, ApiError>;
    fn set_editor(
        &self,
        id: String,
        arguments: Vec<String>,
        picked: Option<std::path::PathBuf>,
    ) -> Result<(), ApiError>;
    /// Selects a node. Fails with `notFound` for an id the open repository
    /// does not have, and `noRepository` when none is open.
    fn select(&self, id: NodeId) -> Result<(), ApiError>;
    /// Clears the selection.
    fn clear_selection(&self) -> Result<(), ApiError>;
    /// The search box's preview (#466): `node` gets the hover highlight
    /// and, when it is off screen, the camera flies to it at its present
    /// distance (not a place in the history). `None` ends the preview;
    /// with `restore` (Esc) the camera flies back to where it was before the
    /// preview first moved it, without it stays (Enter, which navigates on
    /// its own). Never changes the selection. The change arrives as
    /// `hoverChanged`. `notFound` for an id the open repository does not
    /// have, `noRepository` when none is open.
    fn preview_node(&self, node: Option<NodeId>, restore: bool) -> Result<(), ApiError>;
    fn set_lens(&self, lens: LensId) -> Result<(), ApiError>;
    /// Sets the time window of the windowed Git lenses (#558, SDD 9).
    fn set_time_window(&self, window: TimeWindow) -> Result<(), ApiError>;
    /// Reads the CSV or JSON lens file at the full `path` (`~` is the home
    /// folder), makes it the values of the Custom lens and shows that lens
    /// (#561, SDD 9). The file is data: it is size-limited, must be UTF-8
    /// text and keeps its paths inside the repository. `refused` with a
    /// plain message (with the line) for a file that cannot be used,
    /// `noRepository` when none is open. Paths the repository does not hold
    /// are counted in the lens's `note`, not an error.
    fn load_custom_lens(&self, path: String) -> Result<CustomLensLoaded, ApiError>;
    fn set_mode(&self, mode: MapMode) -> Result<(), ApiError>;
    fn set_theme(&self, theme: Theme) -> Result<(), ApiError>;
    fn set_reduced_motion(&self, on: bool) -> Result<(), ApiError>;
    /// Tells the map how much of the window the panels cover (#127), in
    /// CSS pixels. The camera frames the rest.
    fn set_map_insets(&self, insets: MapInsets) -> Result<(), ApiError>;
    /// Sets the wanted width of the docked layout's left column, right
    /// column or both, in CSS pixels (#128); a side left out keeps its
    /// width. Zero on the right collapses the inspector. Clamped, never
    /// refused for its values; refused with `refused` in overlay layout.
    fn set_docked_sizes(&self, left: Option<u32>, right: Option<u32>) -> Result<(), ApiError>;
    /// Opens the folder at `path` as the repository of this window. Fails
    /// with `refused` for anything but an existing folder, and while a
    /// repository with files is already open (one per window in M1; an empty one
    /// is replaced, #137). Resolves once the
    /// open has started; progress arrives as `repoChanged` and
    /// `indexChanged` events.
    fn open_repository(&self, path: String) -> Result<(), ApiError>;
    /// The recent repositories, newest first, at most 10 (#137).
    fn list_recent(&self) -> Result<Vec<RecentEntry>, ApiError>;
    /// Opens the recent repository `id` like `open_repository`. `notFound`
    /// for an id the list does not hold, `refused` for a folder that is
    /// gone.
    fn open_recent(&self, id: u32) -> Result<(), ApiError>;
    /// Takes entry `id` off the list. The index is kept. `notFound` for an
    /// id the list does not hold.
    fn forget_recent(&self, id: u32) -> Result<(), ApiError>;
    /// Indexes the open repository again from scratch. The map keeps the
    /// last good index until the new one is ready. Fails with
    /// `noRepository` when none is open.
    fn rebuild_index(&self) -> Result<(), ApiError>;
    /// Uses the SCIP index file at `path` for the open repository (#457),
    /// or forgets the one in use when `path` is `None`: the path is
    /// remembered in the cache folder and the index is built again, then
    /// the files the index covers get `Exact` connections. What it gave,
    /// or why it was refused, arrives as `links.scip`. Fails with
    /// `refused` for a path that is not a readable file, `noRepository`
    /// when none is open.
    fn use_scip_index(&self, path: Option<String>) -> Result<(), ApiError>;
    /// Lights nothing any more (#348): the map blends back to the plain
    /// lens and `highlight` becomes `None`. Lighting a set is the binary
    /// command `set_highlight` (its node ids can exceed the JSON size).
    fn clear_highlight(&self) -> Result<(), ApiError>;
    /// Whether the focus (#536) lights and draws Possible connections too
    /// (off by default, SDD 6.2). The change arrives as `focusLinksChanged`.
    fn set_focus_possible(&self, include: bool) -> Result<(), ApiError>;

    // Navigation (#129). Each resolves once the move has started; the
    // camera then flies (at most 900 ms, SDD 4.4) and the interface sees it
    // as `cameraChanged` and `locationChanged` events. Any camera input
    // from the user cancels a flight.

    /// Flies to a node. `notFound` for a node the open repository does not
    /// have, `noRepository` when none is open.
    fn fly_to(&self, target: NavTarget) -> Result<(), ApiError>;
    /// Flies to the framing of a zoom level around the centre of the view:
    /// the whole city, the district, the module or the file there. A level
    /// the project skips (SDD 4.2) gives the nearest one it has.
    fn jump_to_level(&self, level: ZoomLevel) -> Result<(), ApiError>;
    /// Up one zoom level; nothing at the top.
    fn go_up(&self) -> Result<(), ApiError>;
    /// Zooms into a node: a unit to Modules, a module to Files, a file to
    /// Symbols (to Code when already at Symbols), a symbol to its file at
    /// Code.
    fn zoom_into(&self, node: NodeId) -> Result<(), ApiError>;
    /// Frames everything, at the project's opening level.
    fn fit_all(&self) -> Result<(), ApiError>;
    /// Turns the camera to `heading`, radians clockwise from north, in one
    /// flight (0 is north). `refused` for a value that is not a number.
    fn set_heading(&self, heading: f64) -> Result<(), ApiError>;
    /// Moves the centre of the view to the ground point `centre` (cells) at
    /// once, with no flight (the minimap drags with it).
    fn pan_to(&self, centre: [f64; 2]) -> Result<(), ApiError>;
    /// Back to the previous place visited, like a browser; nothing when
    /// there is none.
    fn history_back(&self) -> Result<(), ApiError>;
    /// Forward again after `history_back`; nothing when there is none.
    fn history_forward(&self) -> Result<(), ApiError>;

    // The code panel's unsaved edits (#144).

    /// Marks the file `node` as having unsaved edits in the code panel, or
    /// not. Marking fails with `notFound` for a node of another kind,
    /// `noRepository` when none is open, and `refused` past
    /// [`MAX_UNSAVED`] files; an id the index no longer has (a file deleted
    /// on disk) is accepted. Clearing always succeeds.
    fn set_unsaved(&self, node: NodeId, unsaved: bool) -> Result<(), ApiError>;
    /// The page's answer to `closeRequested`: the window closes when
    /// `discard` is set or no file has unsaved edits any more; otherwise
    /// `refused` and the window stays open. Not answering (Cancel) keeps
    /// it open too.
    fn confirm_close(&self, discard: bool) -> Result<(), ApiError>;

    // Showing code at a line (#528).

    /// Asks every webview's inspector to open the code panel on the file
    /// `node` names (or a symbol's file) at `line`, counted from 1; the
    /// request arrives as `codeRequested` with a new `seq`. `notFound` for
    /// an unknown node, a node that is not a file or symbol, or (for a file
    /// that can be read) a line past its end; `refused` for line 0; `noRepository` when none
    /// is open. On a failure nothing changes.
    fn show_code(&self, node: NodeId, line: u32) -> Result<(), ApiError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn node_id_round_trips_above_2_pow_53() {
        for raw in [0, 1, (1u64 << 53) + 1, 0x8000_0000_0000_0001, u64::MAX] {
            let core = atlas_core::NodeId(raw);
            let api = NodeId::from(core);
            assert_eq!(api.0.len(), 16);
            assert_eq!(api.parse().unwrap(), core);
            let json = serde_json::to_string(&api).unwrap();
            assert!(json.starts_with('"'), "{json} must be a string");
            let back: NodeId = serde_json::from_str(&json).unwrap();
            assert_eq!(atlas_core::NodeId::try_from(&back).unwrap(), core);
        }
        assert_eq!(
            NodeId::from(atlas_core::NodeId(u64::MAX)).0,
            "ffffffffffffffff"
        );
    }

    #[test]
    fn node_id_refuses_other_spellings() {
        for bad in [
            "",
            "1",
            "FFFFFFFFFFFFFFFF",
            "0x00000000000001",
            "00000000000000001",
            "000000000000000g",
            "+00000000000000f",
        ] {
            let err = NodeId(bad.into()).parse().unwrap_err();
            assert_eq!(err.code, ErrorCode::NotFound, "{bad}");
        }
    }

    #[test]
    fn node_kind_mirrors_core() {
        for k in atlas_core::NodeKind::ALL {
            let api = NodeKind::from(k);
            assert_eq!(atlas_core::NodeKind::from(api), k);
            // Same wire name as the core type.
            assert_eq!(
                serde_json::to_value(api).unwrap(),
                serde_json::to_value(k).unwrap()
            );
        }
    }

    #[test]
    fn api_error_serialises() {
        let e = ApiError::new(ErrorCode::NoRepository, "no repository is open");
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(
            v,
            json!({"code": "noRepository", "message": "no repository is open"})
        );
        assert_eq!(serde_json::from_value::<ApiError>(v).unwrap(), e);
        let codes: Vec<_> = [
            ErrorCode::NotFound,
            ErrorCode::NoRepository,
            ErrorCode::Busy,
            ErrorCode::Refused,
            ErrorCode::Internal,
        ]
        .iter()
        .map(|c| serde_json::to_value(c).unwrap())
        .collect();
        assert_eq!(
            codes,
            [
                json!("notFound"),
                json!("noRepository"),
                json!("busy"),
                json!("refused"),
                json!("internal")
            ]
        );
    }

    #[test]
    fn envelope_shape() {
        let e = Envelope {
            seq: 7,
            event: ApiEvent::Hello { seq: 6 },
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v, json!({"seq": 7, "event": {"type": "hello", "seq": 6}}));
        assert_eq!(serde_json::from_value::<Envelope>(v).unwrap(), e);
    }

    #[test]
    fn nav_target_shape() {
        let t = NavTarget {
            node: NodeId::from(atlas_core::NodeId(1)),
            level: Some(ZoomLevel::Code),
        };
        let v = serde_json::to_value(&t).unwrap();
        assert_eq!(v, json!({"node": "0000000000000001", "level": "code"}));
        assert_eq!(serde_json::from_value::<NavTarget>(v).unwrap(), t);
        let none: NavTarget =
            serde_json::from_value(json!({"node": "0000000000000001", "level": null})).unwrap();
        assert_eq!(none.level, None);
    }

    #[test]
    fn node_ref_shape() {
        let r = NodeRef {
            id: NodeId::from(atlas_core::NodeId(42)),
            kind: NodeKind::File,
            name: "<b>main.rs</b>".into(),
            path: None,
        };
        assert_eq!(
            serde_json::to_value(&r).unwrap(),
            json!({"id": "000000000000002a", "kind": "file", "name": "<b>main.rs</b>", "path": null})
        );
    }
}
