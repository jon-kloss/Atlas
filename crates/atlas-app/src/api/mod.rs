//! The Tauri side of `atlas-api` (#121): one `async` command wrapper per
//! API command, generic over the Tauri runtime so tests run them under
//! `tauri::test`'s mock runtime, and the event stream ([`EventHub`]).
//!
//! Every wrapper is `async`: Tauri runs sync commands on the main thread,
//! which renders and handles input and must never wait (SDD 18.6). Work that
//! blocks runs on the async runtime's blocking pool.
//!
//! The rule for adding a command or event is in the `atlas-api` crate
//! documentation. The M0 input commands (`crate::input`) are not part of
//! the API: they are a shell-private transport measured by decision 0006.

mod binary;
mod briefing;
mod editors;
mod export;
mod files;
pub mod highlight;
mod hub;
mod intros;
pub mod lenses;
mod links;
mod minimap;
mod search;

use atlas_api::{
    ApiError, Backend, Envelope, ErrorCode, LensId, MapInsets, MapMode, NavTarget, NodeId,
    RecentEntry, Snapshot, Theme, ZoomLevel,
};
use specta_typescript::Typescript;
use std::path::Path;
use std::sync::Arc;
use tauri::ipc::{Channel, Invoke};
use tauri::{AppHandle, Manager, Runtime, Webview};
use tauri_specta::{ErrorHandlingMode, collect_commands};

/// The size of the `get_briefing` frame for `b`, for measurements.
#[must_use]
pub fn briefing_frame_len(b: &atlas_api::briefing::Briefing) -> usize {
    briefing::briefing_frame(b).map_or(0, |f| f.len())
}

pub use binary::{BINARY_COMMANDS, FileEntry, NodePaths, node_paths, request_bytes};
pub(crate) use editors::editor_failure;
pub use hub::{EventHub, Sink};

use crate::nav::NavCommand;
use crate::recent::RecentStore;
use crate::session::{SessionCommand, SessionHandle};

/// The commands of the API, by the name Tauri routes them on. Every entry
/// of `collect_commands!` in [`builder`] is listed here; a test checks it.
pub const API_COMMANDS: &[&str] = &[
    "get_snapshot",
    "subscribe",
    "select",
    "clear_selection",
    "set_lens",
    "set_time_window",
    "load_custom_lens",
    "list_lenses",
    "set_mode",
    "set_theme",
    "set_reduced_motion",
    "set_map_insets",
    "set_docked_sizes",
    "open_repository",
    "list_recent",
    "open_recent",
    "forget_recent",
    "rebuild_index",
    "use_scip_index",
    "clear_highlight",
    "set_focus_possible",
    "fly_to",
    "jump_to_level",
    "go_up",
    "zoom_into",
    "fit_all",
    "set_heading",
    "pan_to",
    "history_back",
    "history_forward",
    "stat_file",
    "close_file",
    "get_overview",
    "get_repo_overview",
    "get_history",
    "set_unsaved",
    "confirm_close",
    "show_code",
    "open_in_editor",
    "editor_options",
    "set_editor",
    "get_first_open",
    "set_first_open",
    "get_intros_seen",
    "mark_intros_seen",
    "search_names",
    "search_text",
    "search_topic",
    "export_list",
    "preview_node",
];

/// The tauri-specta builder holding every API command, for the invoke
/// handler and the TypeScript export.
pub fn builder<R: Runtime>() -> tauri_specta::Builder<R> {
    tauri_specta::Builder::<R>::new()
        .commands(collect_commands![
            get_snapshot::<R>,
            subscribe::<R>,
            select::<R>,
            clear_selection::<R>,
            set_lens::<R>,
            set_time_window::<R>,
            load_custom_lens::<R>,
            lenses::list_lenses::<R>,
            set_mode::<R>,
            set_theme::<R>,
            set_reduced_motion::<R>,
            set_map_insets::<R>,
            set_docked_sizes::<R>,
            open_repository::<R>,
            list_recent::<R>,
            open_recent::<R>,
            forget_recent::<R>,
            rebuild_index::<R>,
            use_scip_index::<R>,
            clear_highlight::<R>,
            set_focus_possible::<R>,
            fly_to::<R>,
            jump_to_level::<R>,
            go_up::<R>,
            zoom_into::<R>,
            fit_all::<R>,
            set_heading::<R>,
            pan_to::<R>,
            history_back::<R>,
            history_forward::<R>,
            files::stat_file::<R>,
            files::close_file::<R>,
            get_overview::<R>,
            get_repo_overview::<R>,
            get_history::<R>,
            set_unsaved::<R>,
            confirm_close::<R>,
            files::show_code::<R>,
            open_in_editor::<R>,
            editors::editor_options::<R>,
            editors::set_editor::<R>,
            briefing::get_first_open::<R>,
            briefing::set_first_open::<R>,
            intros::get_intros_seen::<R>,
            intros::mark_intros_seen::<R>,
            search::search_names::<R>,
            search::search_text::<R>,
            search::search_topic::<R>,
            export::export_list::<R>,
            preview_node::<R>,
        ])
        // Metadata of the binary frames (`atlas_api::frame`).
        .typ::<atlas_api::frame::BytesMeta>()
        .typ::<atlas_api::frame::NodeListMeta>()
        .typ::<atlas_api::frame::SpansMeta>()
        .typ::<atlas_api::frame::FileMeta>()
        .typ::<atlas_api::frame::MinimapMeta>()
        .typ::<atlas_api::links::LinksMeta>()
        .typ::<atlas_api::links::EdgeKind>()
        .typ::<atlas_api::links::UnusedLevel>()
        .typ::<atlas_api::export::ExportFormat>()
        .typ::<atlas_api::SaveOutcome>()
        .typ::<atlas_api::DropNotice>()
        .typ::<atlas_api::overview::SymbolRow>()
        .typ::<atlas_api::NodeId>()
        .typ::<atlas_api::NodeKind>()
        .typ::<atlas_api::briefing::Briefing>()
        .error_handling(ErrorHandlingMode::Result)
        // One shape per type: every API type has the same wire form in both
        // directions, so the `*_Serialize`/`*_Deserialize` split is noise.
        .disable_serde_phases()
}

const BINDINGS_HEADER: &str = "// Generated from crates/atlas-api by `cargo run -p atlas-app --example export-bindings`.\n// Do not edit: crates/atlas-app/tests/bindings.rs fails when this file is stale.";

/// Writes the TypeScript bindings to `path` (normally
/// `ui/src/api/bindings.ts`), with `\n` line endings on every system.
pub fn export_bindings(path: &Path) -> Result<(), String> {
    builder::<tauri::Wry>()
        .export(Typescript::default().header(BINDINGS_HEADER), path)
        .map_err(|e| e.to_string())?;
    // Normalise line endings so the committed file compares byte for byte
    // on Windows too.
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if text.contains('\r') {
        std::fs::write(path, text.replace("\r\n", "\n")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// An invoke handler that sends API commands to `api`, raw-byte commands to
/// the binary handler and everything else to `other` (the M0 input commands).
pub fn merge_handlers<R: Runtime>(
    api: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
    other: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    let binary = binary::handler::<R>();
    move |invoke| {
        let cmd = invoke.message.command();
        if API_COMMANDS.contains(&cmd) {
            api(invoke)
        } else if BINARY_COMMANDS.contains(&cmd) {
            binary(invoke)
        } else {
            other(invoke)
        }
    }
}

/// The desktop backend: snapshots from the event hub, which keeps the
/// published state, and state changes through the main thread's command
/// queue (#124). Every method may block: call it on the blocking pool.
#[derive(Clone)]
pub struct AppBackend {
    pub editors: crate::editor::Settings,
    pub hub: EventHub,
    pub session: SessionHandle,
    /// The recent repositories (#137); `None` when there is no cache
    /// folder to keep them in.
    pub recent: Option<Arc<RecentStore>>,
}

impl Backend for AppBackend {
    fn editor_options(&self) -> Result<atlas_api::EditorOptions, ApiError> {
        self.editors.options()
    }

    fn set_editor(
        &self,
        id: String,
        arguments: Vec<String>,
        picked: Option<std::path::PathBuf>,
    ) -> Result<(), ApiError> {
        self.editors.save(id, arguments, picked)
    }

    fn get_snapshot(&self) -> Result<Snapshot, ApiError> {
        self.hub.snapshot()
    }
    fn select(&self, id: NodeId) -> Result<(), ApiError> {
        self.session.call(SessionCommand::Select(id))
    }
    fn clear_selection(&self) -> Result<(), ApiError> {
        self.session.call(SessionCommand::ClearSelection)
    }
    fn preview_node(&self, node: Option<NodeId>, restore: bool) -> Result<(), ApiError> {
        self.session.call(SessionCommand::Preview { node, restore })
    }
    fn set_lens(&self, lens: LensId) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetLens(lens))
    }
    fn set_time_window(&self, window: atlas_api::TimeWindow) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetTimeWindow(window))
    }
    fn load_custom_lens(&self, path: String) -> Result<atlas_api::CustomLensLoaded, ApiError> {
        if self.hub.snapshot()?.repo.is_none() {
            return Err(ApiError::new(
                ErrorCode::NoRepository,
                "no repository is open",
            ));
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(std::path::PathBuf::from);
        let parsed = crate::repo::custom_lens::read_file(&path, home.as_deref())
            .map_err(|m| ApiError::new(ErrorCode::Refused, m))?;
        let loaded = atlas_api::CustomLensLoaded {
            rows: u32::try_from(parsed.values.len()).unwrap_or(u32::MAX),
            has_height: parsed.has_height,
        };
        self.session
            .call(SessionCommand::LoadCustomLens(Arc::new(parsed.values)))?;
        Ok(loaded)
    }
    fn set_mode(&self, mode: MapMode) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetMode(mode))
    }
    fn set_theme(&self, theme: Theme) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetTheme(theme))
    }
    fn set_reduced_motion(&self, on: bool) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetReducedMotion(on))
    }
    fn set_map_insets(&self, insets: MapInsets) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetMapInsets(insets))
    }
    fn set_docked_sizes(&self, left: Option<u32>, right: Option<u32>) -> Result<(), ApiError> {
        self.session
            .call(SessionCommand::SetDockedSizes { left, right })
    }
    fn open_repository(&self, path: String) -> Result<(), ApiError> {
        // Checked here, on the blocking pool: the main thread never touches
        // the disk for it.
        let root = crate::repo::validate_root(std::path::Path::new(&path))?;
        self.session
            .call(SessionCommand::OpenRepository { root, label: path })
    }
    fn list_recent(&self) -> Result<Vec<RecentEntry>, ApiError> {
        let Some(store) = &self.recent else {
            return Ok(Vec::new());
        };
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(std::path::PathBuf::from);
        Ok(store.load().view(|p| p.is_dir(), home.as_deref()))
    }
    fn open_recent(&self, id: u32) -> Result<(), ApiError> {
        let store = self.recent.as_ref().ok_or_else(no_recent)?;
        let folder = store.folder(id)?;
        let root = crate::repo::validate_root(&folder)?;
        let label = crate::recent::display_path(&folder, None);
        self.session
            .call(SessionCommand::OpenRepository { root, label })
    }
    fn forget_recent(&self, id: u32) -> Result<(), ApiError> {
        self.recent.as_ref().ok_or_else(no_recent)?.forget(id)
    }
    fn rebuild_index(&self) -> Result<(), ApiError> {
        self.session.call(SessionCommand::RebuildIndex)
    }
    fn use_scip_index(&self, path: Option<String>) -> Result<(), ApiError> {
        // The file is checked here, on the blocking pool.
        crate::repo::scip::use_index(path.as_deref())?;
        let r = self.session.call(SessionCommand::RebuildIndex);
        if r.is_err() {
            crate::repo::scip::cancel_request();
        }
        r
    }
    fn clear_highlight(&self) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetHighlight(None))
    }
    fn set_focus_possible(&self, include: bool) -> Result<(), ApiError> {
        self.session.call(SessionCommand::SetFocusPossible(include))
    }
    fn fly_to(&self, target: NavTarget) -> Result<(), ApiError> {
        self.nav(NavCommand::FlyTo(target))
    }
    fn jump_to_level(&self, level: ZoomLevel) -> Result<(), ApiError> {
        self.nav(NavCommand::JumpToLevel(level))
    }
    fn go_up(&self) -> Result<(), ApiError> {
        self.nav(NavCommand::GoUp)
    }
    fn zoom_into(&self, node: NodeId) -> Result<(), ApiError> {
        self.nav(NavCommand::ZoomInto(node))
    }
    fn fit_all(&self) -> Result<(), ApiError> {
        self.nav(NavCommand::FitAll)
    }
    fn set_heading(&self, heading: f64) -> Result<(), ApiError> {
        self.nav(NavCommand::SetHeading(heading))
    }
    fn pan_to(&self, centre: [f64; 2]) -> Result<(), ApiError> {
        self.nav(NavCommand::PanTo(centre))
    }
    fn history_back(&self) -> Result<(), ApiError> {
        self.nav(NavCommand::HistoryBack)
    }
    fn history_forward(&self) -> Result<(), ApiError> {
        self.nav(NavCommand::HistoryForward)
    }
    fn set_unsaved(&self, node: NodeId, unsaved: bool) -> Result<(), ApiError> {
        self.session
            .call(SessionCommand::SetUnsaved { node, unsaved })
    }
    fn confirm_close(&self, discard: bool) -> Result<(), ApiError> {
        self.session.call(SessionCommand::ConfirmClose { discard })
    }
    fn show_code(&self, node: NodeId, line: u32) -> Result<(), ApiError> {
        self.session.call(SessionCommand::ShowCode { node, line })
    }
}

impl AppBackend {
    fn nav(&self, command: NavCommand) -> Result<(), ApiError> {
        self.session.call(SessionCommand::Nav(command))
    }
}

fn no_recent() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "no such recent entry")
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::new(ErrorCode::Internal, e.to_string()))?
}

fn hub<R: Runtime>(app: &AppHandle<R>) -> Result<EventHub, ApiError> {
    app.try_state::<EventHub>()
        .map(|h| h.inner().clone())
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no event hub"))
}

fn backend<R: Runtime>(app: &AppHandle<R>) -> Result<AppBackend, ApiError> {
    let session = app
        .try_state::<SessionHandle>()
        .map(|s| s.inner().clone())
        .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no session"))?;
    Ok(AppBackend {
        editors: editors::settings(app),
        hub: hub(app)?,
        session,
        recent: app
            .try_state::<Arc<RecentStore>>()
            .map(|r| r.inner().clone()),
    })
}

/// Runs `f` on the desktop backend in the blocking pool.
async fn on_backend<R: Runtime, T: Send + 'static>(
    app: &AppHandle<R>,
    f: impl FnOnce(&AppBackend) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    let backend = backend(app)?;
    blocking(move || f(&backend)).await
}

/// The current state the interface mirrors, with the `seq` of the last
/// event it reflects.
#[tauri::command]
pub async fn get_snapshot<R: Runtime>(app: AppHandle<R>) -> Result<Snapshot, ApiError> {
    let hub = hub(&app)?;
    blocking(move || hub.snapshot()).await
}

/// Opens this webview's event stream on `channel` and returns the snapshot
/// it starts from. Events on the channel with `seq` at or below the
/// snapshot's are already in it. A `hello` event arrives first; it may
/// arrive before this call resolves. Call again with a fresh channel after
/// a page reload: a channel serves one call, and the new channel replaces
/// this webview's earlier one.
#[tauri::command]
pub async fn subscribe<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    channel: Channel<Envelope>,
) -> Result<Snapshot, ApiError> {
    let hub = hub(&app)?;
    let label = webview.label().to_owned();
    blocking(move || hub.subscribe(&label, channel)).await
}

/// Selects a node. Resolves once the selection changed; the change
/// arrives as a `selectionChanged` event. Fails with `noRepository` while no
/// repository is open and `notFound` for an id the repository does not have.
#[tauri::command]
pub async fn select<R: Runtime>(app: AppHandle<R>, id: NodeId) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.select(id)).await
}

/// Clears the selection.
#[tauri::command]
pub async fn clear_selection<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.clear_selection()).await
}

/// The search box's preview (#466): lights `node` with the hover highlight
/// and brings it on screen; `None` ends it, `restore` flying the camera back
/// to where it was before the preview.
#[tauri::command]
pub async fn preview_node<R: Runtime>(
    app: AppHandle<R>,
    node: Option<NodeId>,
    restore: bool,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.preview_node(node, restore)).await
}

/// Sets the lens.
#[tauri::command]
pub async fn set_lens<R: Runtime>(app: AppHandle<R>, lens: LensId) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_lens(lens)).await
}

/// Sets the time window of the windowed Git lenses (#558).
#[tauri::command]
pub async fn set_time_window<R: Runtime>(
    app: AppHandle<R>,
    window: atlas_api::TimeWindow,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_time_window(window)).await
}

/// Loads a CSV or JSON lens file as the values of the Custom lens and shows
/// that lens (#561). The answer says how many rows it held; paths the
/// repository does not have are counted in the lens's `note`. `refused` with
/// a plain message for a file that cannot be used.
#[tauri::command]
pub async fn load_custom_lens<R: Runtime>(
    app: AppHandle<R>,
    path: String,
) -> Result<atlas_api::CustomLensLoaded, ApiError> {
    on_backend(&app, move |b| b.load_custom_lens(path)).await
}

/// Switches between the 3D map and the flat 2D plan.
#[tauri::command]
pub async fn set_mode<R: Runtime>(app: AppHandle<R>, mode: MapMode) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_mode(mode)).await
}

/// Sets the colour theme.
#[tauri::command]
pub async fn set_theme<R: Runtime>(app: AppHandle<R>, theme: Theme) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_theme(theme)).await
}

/// Reports the system motion preference to the map.
#[tauri::command]
pub async fn set_reduced_motion<R: Runtime>(app: AppHandle<R>, on: bool) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_reduced_motion(on)).await
}

/// Tells the map how much of the window the panels cover, in CSS pixels.
#[tauri::command]
pub async fn set_map_insets<R: Runtime>(
    app: AppHandle<R>,
    insets: MapInsets,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_map_insets(insets)).await
}

/// Sets the docked layout's column widths in CSS pixels (#128): the rail
/// column (`left`), the inspector column (`right`, zero collapses it), or
/// both. Clamped by the main thread, which then moves the webviews and the
/// map; `refused` in overlay layout.
#[tauri::command]
pub async fn set_docked_sizes<R: Runtime>(
    app: AppHandle<R>,
    left: Option<u32>,
    right: Option<u32>,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_docked_sizes(left, right)).await
}

/// Opens a folder as this window's repository: an existing folder, not a
/// file (a symbolic link to a folder is followed). Fails with `refused`
/// otherwise and while a repository is already open. Resolves when the
/// open has started; `repoChanged` and `indexChanged` events follow.
#[tauri::command]
pub async fn open_repository<R: Runtime>(app: AppHandle<R>, path: String) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.open_repository(path)).await
}

/// The recent repositories, newest first, at most 10. A folder that is
/// gone has `exists` false. Empty when the app has no cache folder.
#[tauri::command]
pub async fn list_recent<R: Runtime>(app: AppHandle<R>) -> Result<Vec<RecentEntry>, ApiError> {
    on_backend(&app, |b| b.list_recent()).await
}

/// Opens the recent repository `id` as `open_repository` does, and puts it
/// first in the list. `notFound` for an id the list does not hold,
/// `refused` for a folder that is gone.
#[tauri::command]
pub async fn open_recent<R: Runtime>(app: AppHandle<R>, id: u32) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.open_recent(id)).await
}

/// Takes the recent repository `id` off the list. Its index stays in the
/// cache. `notFound` for an id the list does not hold.
#[tauri::command]
pub async fn forget_recent<R: Runtime>(app: AppHandle<R>, id: u32) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.forget_recent(id)).await
}

/// Indexes the open repository again from scratch; the map keeps the last
/// good index until the new one is ready. Fails with `noRepository` when
/// none is open.
#[tauri::command]
pub async fn rebuild_index<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.rebuild_index()).await
}

/// Uses a SCIP index file for the open repository, or forgets it with
/// `null` (#457). The path is remembered in the cache folder, never in the
/// repository, and the index is built again; `links.scip` then says how
/// many documents were used and how many were stale, or why the index was
/// refused. Fails with `refused` for a path that is not a readable file and
/// `noRepository` when none is open.
#[tauri::command]
pub async fn use_scip_index<R: Runtime>(
    app: AppHandle<R>,
    path: Option<String>,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.use_scip_index(path)).await
}

/// Lights nothing any more (#348): the map blends back to the plain lens
/// and `highlightChanged` carries `None`. Lighting a set is the binary
/// command `set_highlight`.
#[tauri::command]
pub async fn clear_highlight<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.clear_highlight()).await
}

/// Whether the focus (#536) lights and draws Possible connections too
/// (off by default, SDD 6.2). The change arrives as `focusLinksChanged`.
#[tauri::command]
pub async fn set_focus_possible<R: Runtime>(
    app: AppHandle<R>,
    include: bool,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_focus_possible(include)).await
}

/// Flies to a node (`target.level` to arrive at a given zoom level).
/// Resolves once the flight started; the camera's moves arrive as
/// `cameraChanged` and `locationChanged` events. Fails with `notFound` for
/// a node the repository does not have and `noRepository` when none is open.
#[tauri::command]
pub async fn fly_to<R: Runtime>(app: AppHandle<R>, target: NavTarget) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.fly_to(target)).await
}

/// Flies to the framing of a zoom level around the centre of the view. A
/// level the project skips gives the nearest one it has.
#[tauri::command]
pub async fn jump_to_level<R: Runtime>(
    app: AppHandle<R>,
    level: ZoomLevel,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.jump_to_level(level)).await
}

/// Up one zoom level; nothing at the top.
#[tauri::command]
pub async fn go_up<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.go_up()).await
}

/// Zooms into a node: a unit to Modules, a module to Files, a file to
/// Symbols (Code when already at Symbols), a symbol to its file at Code.
#[tauri::command]
pub async fn zoom_into<R: Runtime>(app: AppHandle<R>, node: NodeId) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.zoom_into(node)).await
}

/// Frames everything, at the project's opening level.
#[tauri::command]
pub async fn fit_all<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.fit_all()).await
}

/// Turns the camera to `heading` (radians clockwise from north; 0 is north)
/// in one flight.
#[tauri::command]
pub async fn set_heading<R: Runtime>(app: AppHandle<R>, heading: f64) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_heading(heading)).await
}

/// Moves the centre of the view to a ground point (cells) at once.
#[tauri::command]
pub async fn pan_to<R: Runtime>(app: AppHandle<R>, centre: [f64; 2]) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.pan_to(centre)).await
}

/// Back to the previous place visited; nothing when there is none.
#[tauri::command]
pub async fn history_back<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.history_back()).await
}

/// Forward again after going back; nothing when there is none.
#[tauri::command]
pub async fn history_forward<R: Runtime>(app: AppHandle<R>) -> Result<(), ApiError> {
    on_backend(&app, |b| b.history_forward()).await
}

/// Marks a file as having unsaved edits in the code panel, or not (#144).
/// The list arrives as an `unsavedChanged` event. Marking fails with
/// `notFound` for a node of another kind and `refused` past 20 files; an id
/// the index no longer has is accepted. Clearing always succeeds.
#[tauri::command]
pub async fn set_unsaved<R: Runtime>(
    app: AppHandle<R>,
    node: NodeId,
    unsaved: bool,
) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.set_unsaved(node, unsaved)).await
}

/// The answer to a `closeRequested` event (#144): closes the window when
/// `discard` is set or no file has unsaved edits any more; `refused`
/// otherwise, and when no close waits. Cancel sends nothing.
#[tauri::command]
pub async fn confirm_close<R: Runtime>(app: AppHandle<R>, discard: bool) -> Result<(), ApiError> {
    on_backend(&app, move |b| b.confirm_close(discard)).await
}

/// The overview of a file or symbol for the inspector (#138), from the
/// graph in memory. `noRepository` before the first open, `notFound` for
/// another kind of node or while the index is not ready.
#[tauri::command]
pub async fn get_overview<R: Runtime>(
    app: AppHandle<R>,
    node: NodeId,
) -> Result<atlas_api::overview::Overview, ApiError> {
    let id = node.parse()?;
    let paths = node_paths(&app)?;
    blocking(move || paths.overview(id)).await
}

/// The overview with nothing selected (#139): the facts about the whole
/// repository, from the graph in memory. `notFound` while the index is not
/// ready.
#[tauri::command]
pub async fn get_repo_overview<R: Runtime>(
    app: AppHandle<R>,
) -> Result<atlas_api::overview::Overview, ApiError> {
    let paths = node_paths(&app)?;
    blocking(move || paths.repo_overview()).await
}

/// The History tab's data (#503, SDD 17.1): for a file (or a symbol, which
/// answers for its file) the commits, first commit, last change, authors by
/// lines and the files that usually change with it; for a module, unit or
/// region the same totals below it and its busiest files. Author names, no
/// e-mails, no commit messages. `noRepository` before the first open,
/// `notFound` while the index is not ready or for another kind of node.
#[tauri::command]
pub async fn get_history<R: Runtime>(
    app: AppHandle<R>,
    node: NodeId,
) -> Result<atlas_api::history::HistoryInfo, ApiError> {
    let id = node.parse()?;
    let paths = node_paths(&app)?;
    blocking(move || paths.history(id)).await
}

/// Opens a file or symbol in the selected editor. A file opens at line 1, a
/// symbol at the first line of its span; `line` and `column` (1-based,
/// characters) from the code panel's cursor replace those. The page names
/// the node, never a path. Fails with `noRepository` before the first open,
/// `notFound` for an id the graph does not have, and `refused` for a module
/// or district, a path outside the repository, or a launch that failed (the
/// message is one plain sentence for the status area). The launcher is not
/// waited on.
#[tauri::command]
pub async fn open_in_editor<R: Runtime>(
    app: AppHandle<R>,
    node: NodeId,
    line: Option<u32>,
    column: Option<u32>,
) -> Result<(), ApiError> {
    let id = node.parse()?;
    let paths = node_paths(&app)?;
    let settings = editors::settings(&app);
    let launcher = app
        .try_state::<crate::editor::SharedLauncher>()
        .map_or_else(crate::editor::system_launcher, |l| l.inner().clone());
    blocking(move || {
        crate::editor::open_in_editor(
            paths.as_ref(),
            launcher.as_ref(),
            &settings.selected()?,
            id,
            line,
            column,
        )
    })
    .await
}

/// Starts the hub with the default session state, the one
/// [`crate::session::Session::new`] starts from.
pub fn spawn_hub() -> std::io::Result<EventHub> {
    spawn_hub_with_theme(Theme::default())
}

/// As [`spawn_hub`], for the start-up `theme` (`--theme`, #126).
pub fn spawn_hub_with_theme(theme: Theme) -> std::io::Result<EventHub> {
    EventHub::spawn(Snapshot {
        theme,
        ..Snapshot::default()
    })
}

#[cfg(test)]
mod tests;
