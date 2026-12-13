//! First launch in the shell (#137): the empty start, the recent list and
//! drops on the window. The rules are in [`crate::drag_drop`],
//! [`crate::recent`] and the session; this only connects them to Tauri.

use std::sync::Arc;

use tauri::{DragDropEvent, Manager, Wry};

use super::MainThreadState;
use crate::args::Options;
use crate::recent::RecentStore;

/// A start with no folder and nothing to measure: the map shows the ground
/// only, with no orbit, and the page shows the drop target. The M0 demo
/// city stays for `--overlay-check`, every bench and an explicit
/// `--buildings`.
pub(super) fn is_empty_start(options: &Options) -> bool {
    options.repo.is_none()
        && !options.overlay_check
        && !options.self_test_capture
        && !options.debug_opaque_page
        && options.bench.is_none()
        && options.buildings.is_none()
}

/// The options the main thread keeps: the empty start does not orbit.
pub(super) fn stored_options(options: &Options) -> Options {
    let mut kept = options.clone();
    if is_empty_start(options) {
        kept.no_orbit = true;
    }
    kept
}

/// Opens the recent list in the cache folder and gives it to Tauri's state
/// for the commands. `None` when there is no cache folder.
pub(super) fn install_recent(handle: &tauri::AppHandle<Wry>) -> Option<Arc<RecentStore>> {
    let store = Arc::new(RecentStore::in_cache()?);
    handle.manage(store.clone());
    Some(store)
}

impl MainThreadState {
    /// A drag over the window (#137). Paths go to the session and nowhere
    /// else: the page only hears whether to highlight the target.
    pub(super) fn drag_drop(&mut self, event: &DragDropEvent) {
        match event {
            DragDropEvent::Enter { .. } => {
                self.session.set_drop_hover(true);
            }
            DragDropEvent::Leave => {
                self.session.set_drop_hover(false);
            }
            DragDropEvent::Drop { paths, .. } => {
                self.session.drop_paths(paths);
            }
            // Not needed: a repeated `Over` changes nothing.
            _ => {}
        }
    }
}
