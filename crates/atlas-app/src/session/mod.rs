//! Session state in Rust (#124, SDD 18.8): selection, hover, location,
//! camera summary, lens, 2D or 3D mode, theme and index state.
//!
//! - [`SessionState`] is the one true copy, owned by the main thread.
//! - The event hub keeps the published [`atlas_api::Snapshot`]: it applies
//!   each event as it stamps the `seq`, so `get_snapshot` and `subscribe`
//!   answer from the hub thread and never wait for the main thread.
//! - Commands from the interface reach the main thread through
//!   [`SessionHandle`]; [`Session::drain`] applies them at the start of a
//!   frame and publishes one event per changed field.
//!
//! What a change does to the map (lens colours, 2D, theme) is wired by
//! #125, #129 and #131; this module only holds and publishes the state.

pub mod camera;
pub mod close;
pub mod command;
mod first_launch;
pub mod focus;
pub mod focus_links;
pub mod frame_rate;
pub mod minimap;
pub mod pick;
pub mod state;

#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod tests;

use std::sync::mpsc::Receiver;

use std::sync::Arc;

use atlas_api::{
    ApiError, ApiEvent, CameraSummary, ErrorCode, Location, NodeId, NodeKind, NodeRef, Theme,
};

use crate::nav::locate::Located;
use crate::nav::{NavCtx, Navigator};

use crate::api::EventHub;
pub use camera::{CameraThrottle, MAX_CAMERA_HZ};
pub use command::{SessionCommand, SessionHandle, Waker};
pub use state::SessionState;

/// Turns a node id into the node the interface names. The index pipeline
/// (#125) installs one with [`Session::set_lookup`].
/// It gets the id as the interface sent it, so with no repository open even
/// a malformed id answers `noRepository`.
pub trait NodeLookup: Send {
    fn node(&self, id: &NodeId) -> Result<NodeRef, ApiError>;

    /// The file that holds a symbol (#129: navigation frames a symbol's
    /// file). `Ok(None)` for an id that is not a symbol of a known file.
    fn file_of(&self, id: &NodeId) -> Result<Option<atlas_core::NodeId>, ApiError> {
        self.node(id).map(|_| None)
    }
}

/// The lookup while no repository is open: every id fails.
pub struct NoRepository;

impl NodeLookup for NoRepository {
    fn node(&self, _id: &NodeId) -> Result<NodeRef, ApiError> {
        Err(ApiError::new(
            ErrorCode::NoRepository,
            "no repository is open",
        ))
    }
}

/// What the shell must do with the open repository, asked for through the
/// API (#125). The session checks it and queues it; the shell takes the
/// queue with [`Session::take_repo_requests`] after each drain.
#[derive(Clone, Debug, PartialEq)]
pub enum RepoRequest {
    Open {
        root: std::path::PathBuf,
        label: String,
    },
    Rebuild,
    /// Light a set of nodes, or nothing (#348).
    Highlight(Option<HighlightAsk>),
    /// Focus on the selection, or on nothing (#536): its connections are
    /// lit and drawn.
    Focus(Option<focus_links::FocusAsk>),
    /// The values of the Custom lens (#561).
    CustomLens(Arc<atlas_scene::CustomValues>),
}

/// A set of nodes to light on the map (#348, decision 0038), as
/// `set_highlight` received it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightAsk {
    /// For the legend; at most [`atlas_api::MAX_HIGHLIGHT_LABEL`] characters.
    pub label: String,
    pub nodes: Arc<[atlas_core::NodeId]>,
    /// A strength tier per node, aligned with `nodes` (#449: blast radius
    /// by depth, 0 brightest); `None` lights every node alike.
    pub tiers: Option<Arc<[u8]>>,
}

/// A highlight as the repository thread resolved it, for the session and
/// the map.
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightShown {
    pub info: atlas_api::Highlight,
    /// Lit files per district and region, for the map's labels.
    pub counts: Arc<atlas_scene::HighlightCounts>,
    pub marks: minimap::HighlightMarks,
}

/// Most commands one frame applies; the rest wait for the next frame, so a
/// flood of commands cannot stretch a frame.
pub const MAX_COMMANDS_PER_FRAME: usize = 64;

/// The main thread's end: the state, the command queue and the hub.
pub struct Session {
    state: SessionState,
    commands: Receiver<command::Pending>,
    hub: EventHub,
    lookup: Box<dyn NodeLookup>,
    camera: CameraThrottle,
    /// The last drain stopped at [`MAX_COMMANDS_PER_FRAME`]: more may wait.
    backlog: bool,
    /// Events published, for tests and diagnostics.
    published: u64,
    /// Repository requests for the shell, in order.
    repo_requests: Vec<RepoRequest>,
    /// Navigation: flights, history, the laid-out city (#129).
    nav: Navigator,
    motion_override: Option<bool>,
    /// What the last location was computed from, so a still camera costs
    /// nothing.
    located: Option<(Located, atlas_api::ZoomLevel)>,
    /// The view the last location was computed for.
    locate_key: Option<LocateKey>,
    /// The city for `get_minimap` (#134), shared with the command wrappers.
    minimap: minimap::MinimapSlot,
    /// The highlight's marks (#348), shared with `get_highlight_marks`.
    marks: minimap::MarksSlot,
    /// Hover events: when the last went out, and a change held back by
    /// the rate limit (#131).
    hover_sent_ms: Option<f64>,
    hover_held: Option<Option<NodeRef>>,
    /// The pick results the pointer last selected and hovered, by node,
    /// so the highlight needs no search (#131).
    recent_picks: Vec<(NodeId, atlas_render::PickResult)>,
    /// Closing the window with unsaved edits (#144).
    close: close::CloseGuard,
    /// The docked layout is in force (#128): `set_docked_sizes` applies.
    docked: bool,
}

/// Most `hoverChanged` events a second (#131).
pub const MAX_HOVER_HZ: f64 = 30.0;

/// What a location depends on besides the city and the scene.
#[derive(Clone, Copy, PartialEq)]
struct LocateKey {
    pose: crate::nav::pose::Pose,
    viewport: glam::DVec2,
    projection: atlas_render::Projection,
    view: crate::layout::PxRect,
    map_level: Option<atlas_scene::ZoomLevel>,
}

/// Test override shared with the block map. Unset, auto or unknown follows the system.
pub(crate) fn motion_override() -> Option<bool> {
    match std::env::var("ATLAS_REDUCED_MOTION").as_deref() {
        Ok("on") => Some(true),
        Ok("off") => Some(false),
        _ => None,
    }
}

impl Session {
    /// A session whose initial state is the default snapshot, the one
    /// [`crate::api::spawn_hub`] starts from. Returns the handle for
    /// Tauri's state; `wake` wakes the event loop after each command.
    pub fn new(hub: EventHub, wake: Waker) -> (Session, SessionHandle) {
        Self::with_theme(hub, wake, Theme::default())
    }

    /// As [`Session::new`], starting with `theme` (it must be the theme the
    /// hub's snapshot has).
    pub fn with_theme(hub: EventHub, wake: Waker, theme: Theme) -> (Session, SessionHandle) {
        let (handle, commands) = SessionHandle::new(wake);
        let session = Session {
            state: SessionState::with_theme(theme),
            commands,
            hub,
            lookup: Box::new(NoRepository),
            camera: CameraThrottle::default(),
            backlog: false,
            published: 0,
            repo_requests: Vec::new(),
            nav: Navigator::default(),
            motion_override: None,
            located: None,
            locate_key: None,
            minimap: handle.minimap.clone(),
            marks: handle.marks.clone(),
            hover_sent_ms: None,
            hover_held: None,
            recent_picks: Vec::new(),
            close: close::CloseGuard::default(),
            docked: false,
        };
        (session, handle)
    }

    /// Builds the session for the app: the hub from Tauri's state, a
    /// waker that posts an empty task to the event loop (as
    /// `input::wake_main` does), and the handle put in Tauri's state for
    /// the command wrappers. Call from `setup`, on the main thread.
    pub fn install<R: tauri::Runtime>(
        app: &tauri::AppHandle<R>,
        theme: Theme,
    ) -> Result<Session, ApiError> {
        use tauri::Manager;
        let hub = app
            .try_state::<EventHub>()
            .map(|h| h.inner().clone())
            .ok_or_else(|| ApiError::new(ErrorCode::Internal, "no event hub"))?;
        let waker = app.clone();
        let (mut session, handle) = Session::with_theme(
            hub,
            std::sync::Arc::new(move || {
                let _ = waker.run_on_main_thread(|| {});
            }),
            theme,
        );
        session.motion_override = motion_override();
        if let Some(on) = session.motion_override {
            session.apply(SessionCommand::SetReducedMotion(on), None)?;
        }
        app.manage(handle);
        Ok(session)
    }

    /// Whether the docked layout is in force (#128). The shell says so once
    /// the layout is decided; until then `set_docked_sizes` is refused.
    pub fn set_docked_layout(&mut self, docked: bool) {
        self.docked = docked;
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// Events published so far.
    pub fn published(&self) -> u64 {
        self.published
    }

    pub fn set_lookup(&mut self, lookup: Box<dyn NodeLookup>) {
        self.lookup = lookup;
        // Names may now resolve.
        self.relocate();
    }

    /// Requests for the shell queued by the last drains, oldest first.
    pub fn take_repo_requests(&mut self) -> Vec<RepoRequest> {
        std::mem::take(&mut self.repo_requests)
    }

    /// Sets and publishes the open repository.
    pub fn set_repo(&mut self, repo: Option<atlas_api::RepoInfo>) -> bool {
        // The levels follow the laid-out city whoever sets the repository
        // (a branch or Git update must not bring back a skipped level).
        let repo = repo.map(|mut r| {
            if self.nav.world().is_some() {
                r.levels = crate::nav::level::levels_from(self.nav.floor());
            }
            r
        });
        if repo.is_none() {
            // No repository: no city for the minimap (#134), nothing lit.
            self.minimap.set(None);
            self.set_highlight(None);
            self.set_focus_lit(None);
        }
        let event = self.state.set_repo(repo);
        self.publish(event)
    }

    /// What the repository thread lit (#348), or nothing: the marks reach
    /// `get_highlight_marks` before `highlightChanged` goes out.
    pub fn set_highlight(&mut self, shown: Option<&HighlightShown>) -> bool {
        self.marks.set(shown.map(|s| s.marks.clone()));
        let event = self.state.set_highlight(shown.map(|s| s.info.clone()));
        self.publish(event)
    }

    /// Asks the repository thread to focus on the selection (#536), with
    /// the Possible toggle as it is now.
    fn ask_focus(&mut self) {
        let s = self.state.snapshot();
        if s.repo.is_none() {
            return;
        }
        let ask = s
            .selection
            .as_ref()
            .and_then(|n| n.id.parse().ok())
            .map(|node| focus_links::FocusAsk {
                node,
                include_possible: s.focus_links.include_possible,
            });
        // The counts of another node are never shown for this one: they go
        // until the repository thread lights the new focus.
        let stale = s
            .focus_links
            .lit
            .as_ref()
            .is_some_and(|l| ask.is_none_or(|a| l.node.parse().ok() != Some(a.node)));
        self.repo_requests.push(RepoRequest::Focus(ask));
        if stale {
            self.set_focus_lit(None);
        }
    }

    /// What the focus lights now (#536), or nothing: `focusLinksChanged`.
    pub fn set_focus_lit(&mut self, lit: Option<atlas_api::FocusLit>) -> bool {
        let links = atlas_api::FocusLinks {
            lit,
            ..self.state.snapshot().focus_links.clone()
        };
        let event = self.state.set_focus_links(links);
        self.publish(event)
    }

    /// Sets and publishes the index state.
    pub fn set_index(&mut self, index: atlas_api::IndexState) -> bool {
        let event = self.state.set_index(index);
        self.publish(event)
    }

    /// Publishes that live updates are on or off, and why (#141).
    pub fn set_live_updates(&mut self, live: atlas_api::LiveUpdates) -> bool {
        let event = self.state.set_live_updates(live);
        self.publish(event)
    }

    /// The window was asked to close (#144): `true` lets it close now.
    /// With unsaved edits in the code panel it answers `false`, and the
    /// page is asked through `closeRequested`; the shell keeps the window
    /// open and closes it once [`Session::take_close`] says so.
    pub fn request_close(&mut self) -> bool {
        let s = self.state.snapshot();
        if self.close.request(!s.unsaved.is_empty()) {
            return true;
        }
        let n = s.close_request.wrapping_add(1);
        let event = self.state.set_close_request(n);
        self.publish(event);
        false
    }

    /// True once after the page confirmed a held-back close (#144).
    pub fn take_close(&mut self) -> bool {
        self.close.take_close()
    }

    /// Publishes the frame rate, or hides it with `None` (#136).
    pub fn set_frame_rate(&mut self, fps: Option<f32>) -> bool {
        let event = self.state.set_frame_rate(fps);
        self.publish(event)
    }

    /// A change on disk reached the map (#141): `filesChanged` with the
    /// nodes it named, `layoutChanged` when plots moved, and the new lookup
    /// when names or paths changed (`None` keeps the one in use). A
    /// selection or hover on a `removed` node is cleared; one the new
    /// lookup knows is refreshed (a renamed file carries its new path); one
    /// it does not know yet (a symbol, before the floors load) stays.
    pub fn files_changed(
        &mut self,
        lookup: Option<Box<dyn NodeLookup>>,
        nodes: Vec<atlas_api::NodeId>,
        more: bool,
        layout_changed: bool,
        removed: &[atlas_api::NodeId],
    ) -> bool {
        if let Some(l) = lookup {
            self.lookup = l;
        }
        let s = self.state.snapshot();
        let files = atlas_api::ChangedFiles {
            generation: s.changed_files.generation.wrapping_add(1),
            nodes,
            more,
        };
        let layout = s.layout_generation.wrapping_add(1);
        let mut changed = false;
        let event = self.state.set_changed_files(files);
        changed |= self.publish(event);
        if layout_changed {
            self.minimap_generation(layout);
            let event = self.state.set_layout_generation(layout);
            changed |= self.publish(event);
        }
        changed | self.refresh_targets(|id| removed.contains(id), false)
    }

    /// The git history's state changed (#443): `historyChanged`. With
    /// `data_changed` the generation moves, so lenses and panels that show
    /// history refresh.
    pub fn history_changed(&mut self, update: &crate::repo::HistoryUpdate) -> bool {
        let now = &self.state.snapshot().history;
        let history = atlas_api::History {
            phase: update.phase,
            commits: update.commits,
            blame_done: update.blame_done,
            blame_total: update.blame_total,
            complete: update.complete,
            oldest_time: update.oldest_time,
            generation: if update.data_changed {
                now.generation.wrapping_add(1)
            } else {
                now.generation
            },
        };
        let event = self.state.set_history(history);
        self.publish(event)
    }

    /// The legend and block filters use history.generation to invalidate
    /// lens values supplied outside the graph (#558, #772). Custom files
    /// also use this signal without a Git repository. Keep all history
    /// status and counts intact. No indexed files or layout changed.
    pub fn lens_values_changed(&mut self) -> bool {
        let mut history = self.state.snapshot().history.clone();
        history.generation = history.generation.wrapping_add(1);
        let event = self.state.set_history(history);
        self.publish(event)
    }

    /// The connections' state changed (#422): `linksChanged`. With `files`
    /// (at most 100 nodes and whether there were more) the generation moves,
    /// so panels that show connections refresh.
    pub fn links_changed(
        &mut self,
        phase: atlas_api::LinksPhase,
        measures_current: bool,
        files: Option<(Vec<atlas_api::NodeId>, bool)>,
    ) -> bool {
        let now = &self.state.snapshot().links;
        // The repository thread wrote it before it sent the connections.
        let scip = crate::repo::scip::status();
        let links = match files {
            Some((nodes, more)) => atlas_api::Links {
                phase,
                measures_current,
                generation: now.generation.wrapping_add(1),
                nodes,
                more,
                scip,
            },
            None => atlas_api::Links {
                phase,
                measures_current,
                scip,
                ..now.clone()
            },
        };
        let event = self.state.set_links(links);
        self.publish(event)
    }

    /// The lookup with every symbol loaded, after live runs (#141): the
    /// selection and hover are looked up again and cleared if gone.
    pub fn set_nodes(&mut self, lookup: Box<dyn NodeLookup>) -> bool {
        self.lookup = lookup;
        self.refresh_targets(|_| false, true)
    }

    /// Looks the selection and hover up again: cleared when `gone` says so,
    /// or when the lookup misses them and `strict`; else refreshed.
    fn refresh_targets(&mut self, gone: impl Fn(&atlas_api::NodeId) -> bool, strict: bool) -> bool {
        let s = self.state.snapshot();
        let (selection, hover) = (s.selection.clone(), s.hover.clone());
        let mut changed = false;
        let now = |this: &Self, r: &atlas_api::NodeRef| -> Option<Option<atlas_api::NodeRef>> {
            if gone(&r.id) {
                return Some(None);
            }
            match this.lookup.node(&r.id) {
                Ok(n) => Some(Some(n)),
                Err(_) if strict => Some(None),
                Err(_) => None,
            }
        };
        if let Some(next) = selection.as_ref().and_then(|r| now(self, r)) {
            let event = self.state.set_selection(next);
            changed |= self.publish(event);
        }
        if let Some(next) = hover.as_ref().and_then(|r| now(self, r)) {
            let event = self.state.set_hover(next);
            changed |= self.publish(event);
        }
        changed
    }

    /// Publishes `event` if there is one. Never blocks. A new selection
    /// is also a new focus (#536), whatever changed it.
    pub fn publish(&mut self, event: Option<ApiEvent>) -> bool {
        let selection = matches!(event, Some(ApiEvent::SelectionChanged { .. }));
        let published = match event {
            Some(e) => {
                self.hub.publish(e);
                self.published += 1;
                true
            }
            None => false,
        };
        if selection {
            self.ask_focus();
        }
        published
    }

    /// Navigation's state (#129).
    pub fn nav(&self) -> &Navigator {
        &self.nav
    }

    /// Navigation's state, for the shell to give it the city and the scene.
    pub fn nav_mut(&mut self) -> &mut Navigator {
        &mut self.nav
    }

    /// The node id of the current selection.
    fn selected(&self) -> Option<NodeId> {
        self.state
            .snapshot()
            .selection
            .as_ref()
            .map(|n| n.id.clone())
    }

    /// [`Session::drain_with`] without the camera: navigation commands
    /// answer `busy`.
    pub fn drain(&mut self) -> bool {
        self.drain_with(None)
    }

    /// The user moved the camera (`before` is the camera before that
    /// input): any flight stops at once.
    pub fn nav_user_moved(&mut self, before: &atlas_render::MapCamera, now_ms: f64) {
        let sel = self.selected();
        self.nav.user_moved(before, now_ms, sel);
    }

    /// One frame of navigation, before drawing: advances a flight into the
    /// camera, records places, and publishes `locationChanged` when the
    /// zoom level or what lies under the centre changed. Returns whether
    /// the flight moved the camera.
    pub fn nav_frame(&mut self, ctx: &mut NavCtx<'_>) -> bool {
        let sel = self.selected();
        let moved = self.nav.frame(ctx, sel);
        self.update_location(ctx);
        moved
    }

    /// Recomputes the location for the camera in `ctx` and publishes it
    /// if it changed. Node names are looked up only when the nodes change.
    pub fn update_location(&mut self, ctx: &NavCtx<'_>) {
        // A still camera costs nothing: the level function and the lookup
        // run only when the view or what it is measured against changed.
        let key = LocateKey {
            pose: crate::nav::pose::Pose::of(ctx.camera),
            viewport: ctx.camera.viewport,
            projection: ctx.camera.projection,
            view: ctx.view,
            map_level: ctx.map_level,
        };
        if self.located.is_some() && self.locate_key == Some(key) {
            return;
        }
        self.locate_key = Some(key);
        let level = crate::nav::level::to_api(self.nav.level(ctx.camera, ctx.map_level));
        let located = self.nav.locate(ctx.camera, ctx.view);
        if self.located == Some((located, level)) {
            return;
        }
        self.located = Some((located, level));
        let location = self.location(located, level);
        let event = self.state.set_location(location);
        self.publish(event);
    }

    /// The interface's names for the located nodes: from the open graph,
    /// else (a district or module the layout made up) from the layout.
    fn location(&self, l: Located, level: atlas_api::ZoomLevel) -> Location {
        let world = self.nav.world();
        let named = |id: Option<atlas_core::NodeId>, kind: NodeKind| -> Option<NodeRef> {
            let id = id?;
            let api = NodeId::from(id);
            if let Ok(node) = self.lookup.node(&api) {
                return Some(node);
            }
            let name = world.and_then(|w| w.name(id))?.to_owned();
            Some(NodeRef {
                id: api,
                kind,
                name,
                path: None,
            })
        };
        let file = named(l.file, NodeKind::File);
        let module = named(l.module, NodeKind::Module).or_else(|| {
            // A module the layout derived from a folder: name it after the
            // folder of its file.
            let dir = file.as_ref()?.path.as_ref()?.rsplit_once('/')?.0.to_owned();
            Some(NodeRef {
                id: NodeId::from(l.module?),
                kind: NodeKind::Module,
                name: dir.rsplit('/').next().unwrap_or(&dir).to_owned(),
                path: Some(dir),
            })
        });
        Location {
            level,
            unit: named(l.unit, NodeKind::Unit),
            module,
            file,
            // Needs symbol ids from picking (see the story's risks): empty
            // in M1.
            symbol: None,
        }
    }

    /// Forgets the location so the next frame publishes it afresh (the
    /// lookup or the city changed).
    pub fn relocate(&mut self) {
        self.located = None;
        self.locate_key = None;
    }

    /// Drain commands after pointer input. Return whether to redraw and
    /// whether navigation owns the camera before the shell fits the city.
    pub(crate) fn drain_for_frame(
        &mut self,
        ctx: &mut NavCtx<'_>,
        before: &atlas_render::MapCamera,
    ) -> (bool, bool) {
        let changed = self.drain_with(Some(ctx));
        let moved = *ctx.camera != *before;
        (changed || moved, moved || self.nav.flying())
    }

    /// Applies the queued commands, at most [`MAX_COMMANDS_PER_FRAME`],
    /// publishes their events and answers them. Navigation commands need
    /// `nav` (the camera and the visible map area); without it they answer
    /// `busy`. Returns whether any state changed (the frame loop marks
    /// itself dirty). Never waits.
    pub fn drain_with(&mut self, mut nav: Option<&mut NavCtx<'_>>) -> bool {
        let mut changed = false;
        let mut taken = 0;
        self.backlog = false;
        while taken < MAX_COMMANDS_PER_FRAME {
            let Ok((command, reply)) = self.commands.try_recv() else {
                return changed;
            };
            taken += 1;
            let result = self.apply(command, nav.as_deref_mut());
            changed |= matches!(result, Ok(true));
            // The caller may have timed out and gone: nothing to do then.
            let _ = reply.send(result.map(|_| ()));
        }
        self.backlog = true;
        changed
    }

    fn apply(
        &mut self,
        command: SessionCommand,
        nav: Option<&mut NavCtx<'_>>,
    ) -> Result<bool, ApiError> {
        let event = match command {
            SessionCommand::Select(id) => {
                let node = self.lookup.node(&id)?;
                self.select(Some(node), nav)
            }
            SessionCommand::ClearSelection => self.select(None, nav),
            SessionCommand::Preview { node: id, restore } => {
                let node = match id {
                    Some(id) => {
                        let node = self.lookup.node(&id)?;
                        // Off screen: fly to it. A node with no plot (not
                        // laid out yet) is still lit when it appears.
                        if let Some(ctx) = nav {
                            match self.run_nav(&crate::nav::NavCommand::Reveal(id), ctx) {
                                Ok(()) => {}
                                Err(e) if e.code == ErrorCode::NotFound => {}
                                Err(e) => return Err(e),
                            }
                        }
                        Some(node)
                    }
                    None => {
                        if let Some(ctx) = nav {
                            self.run_nav(&crate::nav::NavCommand::EndPreview { restore }, ctx)?;
                        }
                        // A pointer hover held back while the preview was lit
                        // takes its place.
                        self.hover_held.take().flatten()
                    }
                };
                // Never the selection: Enter commits with `select`.
                // The preview replaces a hover the pointer had held back.
                self.hover_held = None;
                self.state.set_hover(node)
            }
            SessionCommand::Nav(command) => {
                let Some(ctx) = nav else {
                    return Err(ApiError::new(ErrorCode::Busy, "the map is not ready"));
                };
                self.run_nav(&command, ctx)?;
                return Ok(true);
            }
            SessionCommand::SetLens(lens) => self.state.set_lens(lens),
            SessionCommand::SetTimeWindow(w) => self.state.set_time_window(w),
            SessionCommand::SetMode(mode) => self.state.set_mode(mode),
            SessionCommand::SetTheme(theme) => self.state.set_theme(theme),
            SessionCommand::SetReducedMotion(on) => {
                let on = self.motion_override.unwrap_or(on);
                self.nav.set_reduced_motion(on);
                self.state.set_reduced_motion(on)
            }
            SessionCommand::SetMapInsets(insets) => {
                self.state.set_insets(crate::insets::cap(insets))
            }
            SessionCommand::SetDockedSizes { left, right } => {
                if !self.docked {
                    return Err(ApiError::new(
                        ErrorCode::Refused,
                        "the docked sizes apply in the docked layout only",
                    ));
                }
                let current = self.state.snapshot().docked;
                self.state
                    .set_docked(crate::layout::clamp_docked(current, left, right))
            }
            SessionCommand::OpenRepository { root, label } => {
                if !self.accepts_open() {
                    return Err(ApiError::new(
                        ErrorCode::Refused,
                        "a repository is already open in this window",
                    ));
                }
                self.repo_requests.push(RepoRequest::Open { root, label });
                None
            }
            SessionCommand::SetUnsaved { node, unsaved } => {
                // Clearing always works. Marking needs a repository and
                // refuses other kinds of node; an id the index no longer
                // has (deleted on disk, a tab with edits) is kept, so the
                // window still asks before it closes.
                if unsaved {
                    node.parse()?;
                    match self.lookup.node(&node) {
                        Ok(n) if n.kind != atlas_api::NodeKind::File => {
                            return Err(ApiError::new(ErrorCode::NotFound, "not a file"));
                        }
                        Err(e) if e.code != ErrorCode::NotFound => return Err(e),
                        _ => {}
                    }
                }
                let list = close::with_unsaved(&self.state.snapshot().unsaved, node, unsaved)?;
                self.state.set_unsaved(list)
            }
            SessionCommand::ShowCode { node, line } => {
                if line == 0 {
                    return Err(ApiError::new(ErrorCode::Refused, "lines count from 1"));
                }
                let found = self.lookup.node(&node)?;
                let file = match found.kind {
                    atlas_api::NodeKind::File => found,
                    atlas_api::NodeKind::Symbol => {
                        let id = self.lookup.file_of(&node)?.ok_or_else(|| {
                            ApiError::new(ErrorCode::NotFound, "the symbol has no file")
                        })?;
                        self.lookup.node(&NodeId::from(id))?
                    }
                    _ => {
                        return Err(ApiError::new(ErrorCode::NotFound, "not a file or a symbol"));
                    }
                };
                Some(self.state.request_code(node, file, line))
            }
            SessionCommand::ConfirmClose { discard } => {
                self.close
                    .confirm(discard, self.state.snapshot().unsaved.is_empty())?;
                return Ok(true);
            }
            SessionCommand::RebuildIndex => {
                if self.state.snapshot().repo.is_none() {
                    return Err(ApiError::new(
                        ErrorCode::NoRepository,
                        "no repository is open",
                    ));
                }
                self.repo_requests.push(RepoRequest::Rebuild);
                None
            }
            SessionCommand::LoadCustomLens(values) => {
                if self.state.snapshot().repo.is_none() {
                    return Err(ApiError::new(
                        ErrorCode::NoRepository,
                        "no repository is open",
                    ));
                }
                self.repo_requests.push(RepoRequest::CustomLens(values));
                self.state.set_lens(atlas_api::LensId::Custom)
            }
            SessionCommand::SetHighlight(ask) => {
                if ask.is_some() && self.state.snapshot().repo.is_none() {
                    return Err(ApiError::new(
                        ErrorCode::NoRepository,
                        "no repository is open",
                    ));
                }
                self.repo_requests.push(RepoRequest::Highlight(ask));
                None
            }
            SessionCommand::SetFocusPossible(include) => {
                let links = atlas_api::FocusLinks {
                    include_possible: include,
                    ..self.state.snapshot().focus_links.clone()
                };
                let event = self.state.set_focus_links(links);
                if event.is_some() {
                    self.ask_focus();
                }
                event
            }
        };
        Ok(self.publish(event))
    }

    /// Runs one navigation command and restores the selection a history
    /// step returns to.
    fn run_nav(
        &mut self,
        command: &crate::nav::NavCommand,
        ctx: &mut NavCtx<'_>,
    ) -> Result<(), ApiError> {
        let sel = self.selected();
        let outcome = self.nav.command(command, ctx, sel, &*self.lookup)?;
        if let Some(restore) = outcome.restore_selection {
            // A history step: the place's selection comes back, if its node
            // still exists; it is not a new place.
            let node = restore.and_then(|id| self.lookup.node(&id).ok());
            let event = self.state.set_selection(node);
            self.publish(event);
        }
        Ok(())
    }

    /// A mouse side button (#131): back or forward through the view
    /// history, as `history_back` and `history_forward` do.
    pub fn history_step(&mut self, key: crate::native_input::NavKey, ctx: &mut NavCtx<'_>) -> bool {
        use crate::native_input::NavKey;
        let command = match key {
            NavKey::Back => crate::nav::NavCommand::HistoryBack,
            NavKey::Forward => crate::nav::NavCommand::HistoryForward,
        };
        self.run_nav(&command, ctx).is_ok()
    }

    /// The building with the keyboard focus (#132).
    #[must_use]
    pub fn focused(&self) -> Option<atlas_core::NodeId> {
        self.state.snapshot().focus.as_ref()?.id.parse().ok()
    }

    /// The interface's node for a file of the laid-out city.
    fn file_ref(&self, id: atlas_core::NodeId) -> NodeRef {
        let api = NodeId::from(id);
        self.lookup.node(&api).unwrap_or_else(|_| NodeRef {
            name: api.to_string(),
            id: api,
            kind: NodeKind::File,
            path: None,
        })
    }

    /// Moves the keyboard focus to `id` (or clears it) and publishes it.
    fn set_focus(&mut self, id: Option<atlas_core::NodeId>) -> bool {
        let node = id.map(|id| self.file_ref(id));
        let event = self.state.set_focus(node);
        self.publish(event)
    }

    /// Orders two files of `world` by path, then id: how focus ties break.
    fn by_path(&self, world: &crate::nav::world::NavWorld, a: u32, b: u32) -> std::cmp::Ordering {
        use crate::nav::world::Slot;
        let key = |f: u32| {
            let id = world.node(Slot::File(f));
            let path = id.and_then(|id| self.lookup.node(&NodeId::from(id)).ok()?.path);
            (path, id)
        };
        key(a).cmp(&key(b))
    }

    /// What a key asks of the session (#132): Tab focuses a building in
    /// view, an arrow moves the focus (or pans when nothing is focused or
    /// nothing lies that way), Enter selects the focused building or zooms
    /// into it, Backspace goes up one level, Esc clears the focus and then
    /// the selection, `2` switches between 3D and 2D. Returns whether any
    /// state changed; the caller sees camera moves on `ctx.camera`.
    pub fn key(&mut self, action: crate::native_input::KeyAction, ctx: &mut NavCtx<'_>) -> bool {
        use crate::native_input::{KeyAction as K, key_pan};
        use crate::nav::world::Slot;
        let file_of = |w: &crate::nav::world::NavWorld, id: atlas_core::NodeId| match w.find(id) {
            Some(Slot::File(f)) => Some(f),
            _ => None,
        };
        match action {
            K::FocusNext => {
                if self.focused().is_some() {
                    return false;
                }
                let Some(world) = self.nav.world().cloned() else {
                    return false;
                };
                let selected = self
                    .selected()
                    .and_then(|id| id.parse().ok())
                    .and_then(|id| file_of(&world, id))
                    .filter(|&f| {
                        focus::file_centre(&world, f)
                            .is_some_and(|c| focus::in_view(ctx.camera, ctx.view, c))
                    });
                let centre = crate::nav::target::centre_ground(ctx.camera, ctx.view);
                let first = selected.or_else(|| {
                    let centre = centre?;
                    focus::search_out(&world, ctx.camera, ctx.view, centre, |v| {
                        focus::nearest_to(v, centre, |a, b| self.by_path(&world, a, b))
                    })
                });
                let id = first.and_then(|f| world.node(Slot::File(f)));
                id.is_some() && self.set_focus(id)
            }
            K::Move(dir) => {
                let world = self.nav.world().cloned();
                let from = world.as_ref().and_then(|w| {
                    let f = file_of(w, self.focused()?)?;
                    Some((w, f, focus::file_centre(w, f)?))
                });
                let Some((world, from, at)) = from else {
                    // Nothing focused (a Tab found nothing), or the focused
                    // building has no plot any more: the focus goes and
                    // arrows pan.
                    let cleared = self.focused().is_some() && self.set_focus(None);
                    key_pan(ctx.camera, dir);
                    return cleared;
                };
                let heading = ctx.camera.heading;
                let next = focus::search_out(world, ctx.camera, ctx.view, at, |v| {
                    let c = v
                        .iter()
                        .filter(|x| x.file != from)
                        .map(|x| (x.file, x.world));
                    let n = focus::next_in_direction(at, dir, heading, c, |a, b| {
                        self.by_path(world, *a, *b)
                    })?;
                    Some((n, focus::file_centre(world, n)?.distance(at)))
                });
                let Some(next) = next else {
                    // Nothing that way in view: the view moves on instead.
                    key_pan(ctx.camera, dir);
                    return false;
                };
                if let Some(c) = focus::file_centre(world, next) {
                    focus::keep_in_view(ctx.camera, ctx.view, c);
                }
                let id = world.node(Slot::File(next));
                self.set_focus(id)
            }
            K::Select => {
                let Some(id) = self.focused() else {
                    return false;
                };
                let api = NodeId::from(id);
                if self.selected() == Some(api.clone()) {
                    return self
                        .run_nav(&crate::nav::NavCommand::ZoomInto(api), ctx)
                        .is_ok();
                }
                let node = self.file_ref(id);
                let event = self.select(Some(node), Some(ctx));
                self.publish(event)
            }
            K::Up1 => self.run_nav(&crate::nav::NavCommand::GoUp, ctx).is_ok(),
            K::Clear => {
                if self.focused().is_some() {
                    return self.set_focus(None);
                }
                let event = self.select(None, Some(ctx));
                self.publish(event)
            }
            K::Toggle2d => {
                let mode = match self.state.snapshot().mode {
                    atlas_api::MapMode::ThreeD => atlas_api::MapMode::TwoD,
                    atlas_api::MapMode::TwoD => atlas_api::MapMode::ThreeD,
                };
                let event = self.state.set_mode(mode);
                self.publish(event)
            }
            // The shell launches the editor (`open_selection_in_editor`).
            K::OpenInEditor => false,
        }
    }

    /// The interface's node for a pick result: from the open graph, else
    /// (a district or module the layout made up) named from the layout.
    /// `None` for the ground and for scenes without node ids.
    fn pick_node(&self, result: &atlas_render::PickResult) -> Option<NodeRef> {
        use atlas_render::PickResult as P;
        let id = pick::node_of(result)?;
        let api = NodeId::from(id);
        if let Ok(node) = self.lookup.node(&api) {
            return Some(node);
        }
        let kind = match result {
            P::File { .. } => NodeKind::File,
            P::Module { .. } => NodeKind::Module,
            P::District { .. } => NodeKind::Unit,
            P::Region { .. } => NodeKind::Region,
            P::Ground => return None,
        };
        let name = self.nav.world().and_then(|w| w.name(id))?.to_owned();
        Some(NodeRef {
            id: api,
            kind,
            name,
            path: None,
        })
    }

    fn remember_pick(&mut self, node: &NodeRef, result: atlas_render::PickResult) {
        self.recent_picks.retain(|(id, _)| id != &node.id);
        self.recent_picks.push((node.id.clone(), result));
        if self.recent_picks.len() > 4 {
            self.recent_picks.remove(0);
        }
    }

    /// Applies what a pick answer asks (#131): select, clear, zoom into,
    /// up one level, or a new hover target. Selection and navigation need
    /// `nav` (the camera); without it they are dropped. Returns whether
    /// any state changed.
    pub fn pointer(
        &mut self,
        action: pick::PointerAction,
        nav: Option<&mut NavCtx<'_>>,
        now_ms: f64,
    ) -> bool {
        use pick::PointerAction as A;
        match action {
            A::Select(result) => {
                let cleared = self.click_clears_focus();
                let node = self.pick_node(&result);
                if result != atlas_render::PickResult::Ground && node.is_none() {
                    // Something with no node id (the synthetic city).
                    return cleared;
                }
                if let Some(n) = &node {
                    self.remember_pick(n, result);
                }
                let event = self.select(node, nav);
                self.publish(event) | cleared
            }
            A::ZoomInto(result) => {
                let cleared = self.click_clears_focus();
                let (Some(node), Some(ctx)) = (self.pick_node(&result), nav) else {
                    return cleared;
                };
                self.remember_pick(&node, result);
                let into = crate::nav::NavCommand::ZoomInto(node.id);
                self.run_nav(&into, ctx).is_ok() | cleared
            }
            A::GoUp => {
                let cleared = self.click_clears_focus();
                let Some(ctx) = nav else {
                    return cleared;
                };
                self.run_nav(&crate::nav::NavCommand::GoUp, ctx).is_ok() | cleared
            }
            A::Hover(result) => {
                let node = result.as_ref().and_then(|r| self.pick_node(r));
                if let (Some(n), Some(r)) = (&node, result) {
                    self.remember_pick(n, r);
                }
                self.offer_hover(node, now_ms)
            }
        }
    }

    /// A click on the map starts the keyboard over (#339): the map focus
    /// goes, so the next Tab begins at the selection and does not move on
    /// to a panel. Returns whether the focus changed.
    fn click_clears_focus(&mut self) -> bool {
        self.focused().is_some() && self.set_focus(None)
    }

    /// A new hover target: published at once unless one went out less
    /// than 1/[`MAX_HOVER_HZ`] s ago, then held for
    /// [`Session::flush_hover`]. Only a change is published.
    fn offer_hover(&mut self, node: Option<NodeRef>, now_ms: f64) -> bool {
        if self.state.snapshot().hover == node {
            self.hover_held = None;
            return false;
        }
        let gap = 1000.0 / MAX_HOVER_HZ;
        if self
            .hover_sent_ms
            .is_some_and(|t| now_ms - t < gap && now_ms >= t)
        {
            self.hover_held = Some(node);
            return false;
        }
        self.hover_sent_ms = Some(now_ms);
        let event = self.state.set_hover(node);
        self.publish(event)
    }

    /// Publishes a hover change the rate limit held back, once its time
    /// has come. Call once a frame.
    pub fn flush_hover(&mut self, now_ms: f64) -> bool {
        match self.hover_held.take() {
            Some(node) => self.offer_hover(node, now_ms),
            None => false,
        }
    }

    /// What the renderer's highlight should show for `id` (the selection
    /// or hover) in the scene `data`: the pick the pointer made, else the
    /// node's own entry in the scene, else (a symbol) its file's.
    #[must_use]
    pub fn highlight_of(
        &self,
        id: &NodeId,
        data: Option<&atlas_scene::SceneData>,
    ) -> Option<atlas_render::PickResult> {
        if let Some((_, r)) = self.recent_picks.iter().find(|(n, _)| n == id) {
            return Some(*r);
        }
        let data = data?;
        let core = id.parse().ok()?;
        pick::pick_of_node(data, core).or_else(|| {
            let file = self.lookup.file_of(id).ok().flatten()?;
            pick::pick_of_node(data, file)
        })
    }

    /// Sets the selection; a change is a new place in the view history.
    fn select(&mut self, node: Option<NodeRef>, nav: Option<&mut NavCtx<'_>>) -> Option<ApiEvent> {
        let before = self.selected();
        let event = self.state.set_selection(node);
        if event.is_some()
            && let Some(ctx) = nav
        {
            // A manual move that rested before the click is a place first.
            self.nav.settle_rest(ctx.camera, ctx.now_ms, before.clone());
            let after = self.selected();
            self.nav.selection_changed(ctx.camera, before, after);
        }
        event
    }

    /// The scene data changed (a scene snapshot): navigation's level checks
    /// use it from now on.
    pub fn set_nav_scene(&mut self, data: Arc<atlas_scene::SceneData>) {
        // Pick indexes belong to the scene they were made in.
        self.recent_picks.clear();
        self.nav.set_scene(data);
        self.relocate();
    }

    /// The laid-out city changed: navigation uses it from now on.
    pub fn set_nav_world(&mut self, world: Arc<crate::nav::world::NavWorld>) {
        // A focus on a building the new city does not have goes (#132).
        if self.focused().is_some_and(|id| world.find(id).is_none()) {
            self.set_focus(None);
        }
        // The minimap fetches again on `layoutChanged` (#134): the city is
        // in the slot before the event goes out.
        let generation = self.state.snapshot().layout_generation.wrapping_add(1);
        self.minimap.set(Some(minimap::MinimapSource {
            city: world.city.clone(),
            generation,
        }));
        let event = self.state.set_layout_generation(generation);
        self.publish(event);
        self.nav.set_world(world);
        self.relocate();
        self.publish_levels();
    }

    /// Tells the page which zoom levels the project has (SDD 4.2: the ones
    /// coarser than its opening level are skipped).
    fn publish_levels(&mut self) {
        // `set_repo` fills in the levels; an unchanged value publishes nothing.
        let repo = self.state.snapshot().repo.clone();
        if repo.is_some() {
            self.set_repo(repo);
        }
    }

    /// A live change moved plots: the rows in the slot carry the new
    /// generation.
    fn minimap_generation(&self, generation: u32) {
        if let Some(mut source) = self.minimap.get() {
            source.generation = generation;
            self.minimap.set(Some(source));
        }
    }

    /// [`Session::camera`] with the summary of the map camera.
    pub fn map_camera(&mut self, camera: &atlas_render::MapCamera, now_ms: f64) {
        self.camera(camera::summary(camera), now_ms);
    }

    /// Called once a frame with the camera as drawn. Publishes
    /// `cameraChanged` at most [`MAX_CAMERA_HZ`] times a second and only
    /// when it moved.
    pub fn camera(&mut self, current: CameraSummary, now_ms: f64) {
        // A broken camera would serialise as null and stop every later
        // comparison: keep the last good summary instead.
        if !camera::is_finite(&current) {
            return;
        }
        if self
            .camera
            .offer(&self.state.snapshot().camera, &current, now_ms)
        {
            let event = self.state.set_camera(current);
            self.publish(event);
        }
    }

    /// A camera change is held back by the rate limit, or commands are
    /// still queued, or a flight runs: the event loop must come back for
    /// them. Clears by itself once the camera is still, no flight runs and
    /// the queue is empty, so it never keeps an idle app drawing.
    pub fn wants_frame(&self) -> bool {
        self.camera.pending() || self.backlog || self.nav.flying() || self.hover_held.is_some()
    }
}
