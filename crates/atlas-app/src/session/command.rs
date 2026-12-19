//! Commands from the async runtime to the main thread (#124, SDD 18.6).
//!
//! A command wrapper runs on the blocking pool: it queues a
//! [`SessionCommand`] with a reply slot, wakes the event loop and waits for
//! the main thread's answer. The main thread drains the queue at the start
//! of a frame ([`super::Session::drain`]) and never waits on it.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::Duration;

use atlas_api::{ApiError, ErrorCode, LensId, MapInsets, MapMode, NodeId, Theme, TimeWindow};

/// What the interface asks of the main thread.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionCommand {
    Select(NodeId),
    ClearSelection,
    SetLens(LensId),
    SetTimeWindow(TimeWindow),
    /// The values of the Custom lens, read from a file (#561); shows the lens.
    LoadCustomLens(std::sync::Arc<atlas_scene::CustomValues>),
    SetMode(MapMode),
    SetTheme(Theme),
    SetReducedMotion(bool),
    SetMapInsets(MapInsets),
    /// The docked columns' wanted widths (#128); `None` keeps a side.
    SetDockedSizes {
        left: Option<u32>,
        right: Option<u32>,
    },
    /// Open the canonical folder `root`; `label` is the path as the user
    /// gave it, for the interface only.
    OpenRepository {
        root: std::path::PathBuf,
        label: String,
    },
    RebuildIndex,
    /// Light a set of nodes on the map, or nothing (#348).
    SetHighlight(Option<super::HighlightAsk>),
    /// A search preview (#466): the node gets the hover highlight and is
    /// brought on screen if it is off it; `None` ends the preview, and
    /// `restore` then takes the camera back to where it was before it.
    Preview {
        node: Option<NodeId>,
        restore: bool,
    },
    /// Navigation (#129): applied with the camera on the main thread.
    Nav(crate::nav::NavCommand),
    /// The code panel has, or no longer has, unsaved edits in a file (#144).
    SetUnsaved {
        node: NodeId,
        unsaved: bool,
    },
    /// Show a file's code at a line in every webview's inspector (#528).
    ShowCode {
        node: NodeId,
        line: u32,
    },
    /// The page's answer to a held-back close (#144).
    ConfirmClose {
        discard: bool,
    },
    /// The focus lights and draws Possible connections too, or not (#536).
    SetFocusPossible(bool),
}

/// A command and where its answer goes.
pub(super) type Pending = (SessionCommand, SyncSender<Result<(), ApiError>>);

/// How long a command waits for the main thread before it reports `busy`.
/// The main thread answers within a frame or two; this only bounds a hang.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// Wakes the event loop so the main thread drains the queue.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// The async runtime's end of the queue, kept in Tauri's state. Cheap to
/// clone.
#[derive(Clone)]
pub struct SessionHandle {
    tx: Sender<Pending>,
    wake: Waker,
    /// The laid-out city for `get_minimap` (#134); the session writes it.
    pub minimap: super::minimap::MinimapSlot,
    /// The highlight's marks for `get_highlight_marks` (#348).
    pub marks: super::minimap::MarksSlot,
}

impl SessionHandle {
    /// A handle and the receiver for the main thread. `wake` is called after
    /// each command is queued.
    pub fn new(wake: Waker) -> (SessionHandle, Receiver<Pending>) {
        let (tx, rx) = mpsc::channel();
        (
            SessionHandle {
                tx,
                wake,
                minimap: Default::default(),
                marks: Default::default(),
            },
            rx,
        )
    }

    /// Queues `command`, wakes the main thread and waits for its answer.
    /// Blocks: call it from the blocking pool, never from the main thread.
    pub fn call(&self, command: SessionCommand) -> Result<(), ApiError> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.tx.send((command, reply)).map_err(|_| gone())?;
        (self.wake)();
        match answer.recv_timeout(REPLY_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(ApiError::new(
                ErrorCode::Busy,
                "the map did not answer in time; the command may still apply",
            )),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(gone()),
        }
    }
}

fn gone() -> ApiError {
    ApiError::new(ErrorCode::Internal, "the map has stopped")
}
