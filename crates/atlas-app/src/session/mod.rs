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
pub mod command;
pub mod frame_rate;
pub mod state;

#[cfg(test)]
mod tests;

use std::sync::mpsc::Receiver;

use atlas_api::{ApiError, ApiEvent, CameraSummary, ErrorCode, NodeId, NodeRef, Theme};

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
        let (session, handle) = Session::with_theme(
            hub,
            std::sync::Arc::new(move || {
                let _ = waker.run_on_main_thread(|| {});
            }),
            theme,
        );
        app.manage(handle);
        Ok(session)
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
    }

    /// Requests for the shell queued by the last drains, oldest first.
    pub fn take_repo_requests(&mut self) -> Vec<RepoRequest> {
        std::mem::take(&mut self.repo_requests)
    }

    /// Sets and publishes the open repository.
    pub fn set_repo(&mut self, repo: Option<atlas_api::RepoInfo>) -> bool {
        let event = self.state.set_repo(repo);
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
            let event = self.state.set_layout_generation(layout);
            changed |= self.publish(event);
        }
        changed | self.refresh_targets(|id| removed.contains(id), false)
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

    /// Publishes `event` if there is one. Never blocks.
    pub fn publish(&mut self, event: Option<ApiEvent>) -> bool {
        match event {
            Some(e) => {
                self.hub.publish(e);
                self.published += 1;
                true
            }
            None => false,
        }
    }

    /// Applies the queued commands, at most [`MAX_COMMANDS_PER_FRAME`],
    /// publishes their events and answers them. Returns whether any state
    /// changed (the frame loop marks itself dirty). Never waits.
    pub fn drain(&mut self) -> bool {
        let mut changed = false;
        let mut taken = 0;
        self.backlog = false;
        while taken < MAX_COMMANDS_PER_FRAME {
            let Ok((command, reply)) = self.commands.try_recv() else {
                return changed;
            };
            taken += 1;
            let result = self.apply(command);
            changed |= matches!(result, Ok(true));
            // The caller may have timed out and gone: nothing to do then.
            let _ = reply.send(result.map(|_| ()));
        }
        self.backlog = true;
        changed
    }

    fn apply(&mut self, command: SessionCommand) -> Result<bool, ApiError> {
        let event = match command {
            SessionCommand::Select(id) => {
                let node = self.lookup.node(&id)?;
                self.state.set_selection(Some(node))
            }
            SessionCommand::ClearSelection => self.state.set_selection(None),
            SessionCommand::SetLens(lens) => self.state.set_lens(lens),
            SessionCommand::SetMode(mode) => self.state.set_mode(mode),
            SessionCommand::SetTheme(theme) => self.state.set_theme(theme),
            SessionCommand::SetMapInsets(insets) => {
                self.state.set_insets(crate::insets::cap(insets))
            }
            SessionCommand::OpenRepository { root, label } => {
                if self.state.snapshot().repo.is_some()
                    || self
                        .repo_requests
                        .iter()
                        .any(|r| matches!(r, RepoRequest::Open { .. }))
                {
                    return Err(ApiError::new(
                        ErrorCode::Refused,
                        "a repository is already open in this window",
                    ));
                }
                self.repo_requests.push(RepoRequest::Open { root, label });
                None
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
        };
        Ok(self.publish(event))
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
    /// still queued: the event loop must come back for them. Clears by
    /// itself once the camera is still and the queue is empty, so it never
    /// keeps an idle app drawing.
    pub fn wants_frame(&self) -> bool {
        self.camera.pending() || self.backlog
    }
}
