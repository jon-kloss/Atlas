//! The open repository in the render loop (#125): starting it, draining
//! what its thread built into the map and the session at the start of a
//! frame, framing the city, and stopping it at shutdown. The pipeline and
//! the scene building are in [`crate::repo`]; nothing here waits.

use std::path::PathBuf;
use std::sync::Arc;

use atlas_api::{IndexError, IndexPhase, IndexState, MapMode, RepoInfo};
use tauri::Manager;

use super::{MainThreadState, MapRenderer, city_bounds};
use crate::api::NodePaths;
use crate::repo::labels::{apply_scene, clear_scene};
use crate::repo::live::Watching;
use crate::repo::nodes::{Lookup, SharedPaths};
use crate::repo::pipeline::ColdIndex;
use crate::repo::{OpenRepo, RepoOptions, RepoUpdate, SHUTDOWN_LIMIT, repo_name};

/// The repository part of the main thread's state.
#[derive(Default)]
pub(super) struct RepoView {
    pub open: Option<OpenRepo>,
    /// Given to Tauri's state at the first open (#140's file paths).
    paths: Option<Arc<SharedPaths>>,
    /// The lens descriptions `list_lenses` answers from (#135).
    lenses: Option<Arc<crate::api::lenses::LensCatalog>>,
    /// The branch from the driver, kept to rebuild `RepoInfo`.
    info: Option<RepoInfo>,
    /// The fit-all view was set for a city, and for the ready one.
    fitted_city: bool,
    fitted_ready: bool,
    /// The frame-rate meter, made at the first frame from `--show-frame-rate`
    /// (#136).
    meter: Option<crate::session::frame_rate::FrameMeter>,
    /// The recent repositories (#137): an open is recorded here.
    recent: Option<Arc<crate::recent::RecentStore>>,
    /// The last highways the ribbon thread sent (#454), kept while a focus
    /// draws its own ribbons (#536) so they come back when it ends.
    highways: Option<crate::repo::ribbons::RibbonsShown>,
    /// A focus draws its ribbons (#536).
    focus_on: bool,
}

impl RepoView {
    pub(super) fn new(recent: Option<Arc<crate::recent::RecentStore>>) -> Self {
        RepoView {
            recent,
            ..RepoView::default()
        }
    }
}

impl MainThreadState {
    /// Opens the canonical folder `root` as this window's repository. The
    /// map's demo city goes; the orbit stops. Errors become the index
    /// state, never a panic.
    pub(super) fn open_repo(&mut self, root: PathBuf, label: String) {
        // An empty repository is replaced (#137): stop it first.
        self.stop_repo();
        self.window
            .app_handle()
            .state::<crate::editor::Settings>()
            .set_root(root.clone());
        self.repo.fitted_city = false;
        self.repo.fitted_ready = false;
        self.repo.highways = None;
        self.repo.focus_on = false;
        self.record_recent(&root);
        if let Some(map) = self.map.as_mut() {
            clear_scene(map);
        }
        // Another city: no places, flights or layout from the last one,
        // and nothing lit (#348).
        self.session.nav_mut().clear();
        self.session.set_highlight(None);
        self.session.set_focus_lit(None);
        self.bounds = city_bounds((1, 1));
        self.reframe();
        let info = RepoInfo {
            name: repo_name(&root),
            branch: None,
            detached_at: None,
            root_label: label,
            levels: RepoInfo::all_levels(),
            git: atlas_api::GitState::None,
        };
        self.session.set_repo(Some(info.clone()));
        self.session
            .set_live_updates(atlas_api::LiveUpdates::default());
        self.repo.info = Some(info);
        self.session.set_index(IndexState {
            phase: IndexPhase::Indexing,
            ..IndexState::default()
        });
        let handle = self.window.app_handle().clone();
        if self.repo.paths.is_none() {
            let paths = Arc::new(SharedPaths::default());
            let provider: Arc<dyn NodePaths> = paths.clone();
            handle.manage(provider);
            self.repo.paths = Some(paths);
        }
        match &self.repo.lenses {
            Some(c) => c.clear(),
            None => {
                let catalog = Arc::new(crate::api::lenses::LensCatalog::default());
                handle.manage(catalog.clone());
                self.repo.lenses = Some(catalog);
            }
        }
        // A failed start leaves no repository open, so the interface can
        // open one again.
        let failed = |m: String| IndexState {
            phase: IndexPhase::Error,
            error: Some(IndexError {
                message: m,
                log_path: None,
            }),
            ..IndexState::default()
        };
        let cache_root = match atlas_graph::location::cache_root_from_env() {
            Ok(c) => c,
            Err(e) => {
                self.session.set_index(failed(e.to_string()));
                self.session.set_repo(None);
                self.repo.info = None;
                return;
            }
        };
        let options = RepoOptions {
            cache_root,
            pipeline: Arc::new(ColdIndex::default()),
            lens: self.session.state().snapshot().lens,
            theme: self.session.state().snapshot().theme,
            live: Arc::new(Watching::default()),
        };
        let wake = Arc::new(move || {
            let _ = handle.run_on_main_thread(|| {});
        });
        match OpenRepo::open(root, options, wake) {
            Ok(r) => self.repo.open = Some(r),
            Err(e) => {
                self.session.set_index(failed(format!(
                    "could not start the repository thread: {e}"
                )));
            }
        }
        self.update_wake();
    }

    /// Puts `root` first in the recent list, off the main thread: the file
    /// is small, but the main thread never waits on the disk.
    fn record_recent(&self, root: &std::path::Path) {
        let Some(store) = self.repo.recent.clone() else {
            return;
        };
        let root = root.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("atlas-recent".into())
            .spawn(move || {
                if let Err(e) = store.record(&root) {
                    // No path in the message: it is personal data.
                    eprintln!("atlas-app: could not update the recent list: {}", e.message);
                }
            });
        if let Err(e) = spawned {
            eprintln!("atlas-app: could not start the recent list thread: {e}");
        }
    }

    /// One frame was drawn at `now_ms` (#136). With `--show-frame-rate` the
    /// frame rate reaches the status area once a second; without it nothing
    /// is sent, and the meter does no work.
    pub(super) fn frame_rate_tick(&mut self, now_ms: f64) {
        let show = self.options.show_frame_rate;
        let meter = self
            .repo
            .meter
            .get_or_insert_with(|| crate::session::frame_rate::FrameMeter::new(show));
        if let Some(fps) = meter.frame(now_ms) {
            self.session.set_frame_rate(Some(fps));
        }
    }

    /// Takes the session's repository requests, then applies what the
    /// repository thread built since the last frame, within the frame
    /// budget. Returns whether anything changed.
    pub(super) fn repo_frame(&mut self) -> bool {
        let mut changed = false;
        for request in self.session.take_repo_requests() {
            match request {
                crate::session::RepoRequest::Open { root, label } => {
                    self.open_repo(root, label);
                    changed = true;
                }
                crate::session::RepoRequest::Rebuild => {
                    if let Some(r) = &self.repo.open {
                        r.session.rebuild();
                    }
                }
                crate::session::RepoRequest::CustomLens(values) => {
                    if let Some(r) = &self.repo.open {
                        r.session.set_custom_lens(values);
                    }
                }
                crate::session::RepoRequest::Highlight(ask) => {
                    if let Some(r) = &self.repo.open {
                        r.session.set_highlight(ask);
                    }
                }
                crate::session::RepoRequest::Focus(ask) => {
                    if let Some(r) = &self.repo.open {
                        r.session.set_focus(ask);
                    }
                }
            }
        }
        self.apply_view();
        let Some(mut open) = self.repo.open.take() else {
            return changed;
        };
        open.set_lens(self.session.state().snapshot().lens);
        open.set_time_window(self.session.state().snapshot().time_window);
        open.set_theme(self.session.state().snapshot().theme);
        let now = self.now_ms();
        changed |= open.drain(|u| self.repo_update(u, now));
        self.repo.open = Some(open);
        self.repo_grain();
        changed
    }

    /// Highways at Systems and Modules level only (#454): passes the zoom
    /// level's grain on when it changed (one small compare a frame). Going
    /// closer clears the map's highways at once, without waiting for the
    /// repository threads.
    pub(super) fn repo_grain(&mut self) {
        let grain = self
            .map
            .as_ref()
            .and_then(MapRenderer::zoom_level)
            .and_then(atlas_scene::ribbons::Grain::for_level);
        let Some(open) = self.repo.open.as_mut() else {
            return;
        };
        if open.grain() == grain {
            return;
        }
        open.set_grain(grain);
        // A focus keeps its own ribbons at every level (#536).
        if grain.is_none()
            && !self.repo.focus_on
            && let Some(map) = self.map.as_mut()
            && map.renderer().ribbon_count() > 0
        {
            map.set_ribbons(&[]);
            self.dirty = true;
        }
    }

    fn repo_update(&mut self, update: RepoUpdate, now_ms: f64) {
        match update {
            RepoUpdate::Detached(at) => {
                if let Some(info) = self.repo.info.as_mut() {
                    info.detached_at = at;
                    let info = info.clone();
                    self.session.set_repo(Some(info));
                }
            }
            RepoUpdate::Branch(branch) => {
                if let Some(info) = self.repo.info.as_mut() {
                    info.branch = branch;
                    // The levels come from the layout, which the session has.
                    if let Some(now) = self.session.state().snapshot().repo.as_ref() {
                        info.levels.clone_from(&now.levels);
                    }
                    let info = info.clone();
                    self.session.set_repo(Some(info));
                }
            }
            RepoUpdate::Git(git) => {
                if let Some(info) = self.repo.info.as_mut() {
                    info.git = git;
                    let info = info.clone();
                    self.session.set_repo(Some(info));
                }
            }
            RepoUpdate::Index(state) => {
                self.session.set_index(state);
            }
            RepoUpdate::Scene(batch, labels) => {
                // Navigation's level checks read the scene data, with or
                // without a renderer (#129).
                for d in &batch.diffs {
                    if let atlas_scene::diff::SceneDiff::Snapshot(snap) = d {
                        self.session.set_nav_scene(snap.data.clone());
                    }
                }
                if let Some(map) = self.map.as_mut()
                    && let Err(e) = apply_scene(map, &batch, labels, now_ms)
                {
                    eprintln!("atlas-app: scene batch {} refused: {e}", batch.version);
                }
            }
            RepoUpdate::City { extent, world, .. } => {
                self.bounds = city_bounds(extent);
                self.session.set_nav_world(world);
                // Fit-all when the first plots land, unless the user has
                // moved the camera.
                if !self.repo.fitted_city && !self.user_camera {
                    self.reframe();
                }
                self.repo.fitted_city = true;
            }
            RepoUpdate::Ready { nodes, .. } => {
                self.session.set_lookup(Box::new(Lookup(nodes.clone())));
                if let Some(p) = &self.repo.paths {
                    p.set(nodes);
                }
                // Ready: the fit-all view again, unless the user moved. A
                // project under 30 files opens at the Files level and a
                // single file at Symbols: `reframe` frames it at that level
                // (#129).
                if !self.repo.fitted_ready && !self.user_camera {
                    self.reframe();
                }
                self.repo.fitted_ready = true;
            }
            RepoUpdate::Live(status) => {
                self.session.set_live_updates(atlas_api::LiveUpdates {
                    on: status.on,
                    reason: status.reason,
                });
            }
            // Its scene diff is applied (it came first); the next frame
            // presents it. The timing line is printed by `OpenRepo::drain`.
            RepoUpdate::Changed(change) => {
                self.session.files_changed(
                    change
                        .nodes
                        .clone()
                        .map(|n| Box::new(Lookup(n)) as Box<dyn crate::session::NodeLookup>),
                    change.files,
                    change.more,
                    change.layout_changed,
                    &change.removed,
                );
                if let (Some(p), Some(n)) = (&self.repo.paths, change.nodes) {
                    p.set(n);
                }
            }
            RepoUpdate::Lenses(lenses) => {
                if let Some(c) = &self.repo.lenses {
                    c.set(lenses);
                }
            }
            RepoUpdate::Links(links) => {
                self.session
                    .links_changed(links.phase, links.measures_current, links.files);
            }
            RepoUpdate::History(history) => {
                self.session.history_changed(&history);
            }
            RepoUpdate::GitValues => {
                self.session.git_values_changed();
            }
            RepoUpdate::Highlight(shown) => {
                if let Some(map) = self.map.as_mut() {
                    map.set_highlight_counts(shown.as_ref().map(|s| s.counts.clone()));
                }
                self.session.set_highlight(shown.as_ref());
            }
            RepoUpdate::Ribbons(shown) => {
                // Highways of a grain the map has left are stale (the level
                // changed while they were built): never shown. While a
                // focus draws they wait for it to end (#536).
                let current = self.repo.open.as_ref().map(OpenRepo::grain);
                let stale = !shown.ribbons.is_empty() && current.is_some_and(|g| g != shown.grain);
                if !stale
                    && !self.repo.focus_on
                    && let Some(map) = self.map.as_mut()
                {
                    map.set_ribbons(&shown.ribbons);
                }
                self.repo.highways = Some(shown);
            }
            RepoUpdate::Focus(shown) => self.focus_update(shown),
            RepoUpdate::Nodes(nodes) => {
                self.session.set_nodes(Box::new(Lookup(nodes.clone())));
                if let Some(p) = &self.repo.paths {
                    p.set(nodes);
                }
            }
        }
    }

    /// The focus is lit with its ribbons, or ended (#536). Pulses run only
    /// while a focus is on (open point E): highways at rest have none.
    fn focus_update(&mut self, shown: Option<crate::repo::focus::FocusShown>) {
        self.repo.focus_on = shown.is_some();
        let lit = shown.as_ref().map(|f| f.lit.clone());
        if let Some(map) = self.map.as_mut() {
            match &shown {
                Some(f) => map.set_ribbons(&f.ribbons),
                None => {
                    // The highways of the level shown come back.
                    let grain = self.repo.open.as_ref().map(OpenRepo::grain);
                    let back = self
                        .repo
                        .highways
                        .as_ref()
                        .filter(|h| grain.is_some_and(|g| g.is_some() && g == h.grain));
                    map.set_ribbons(back.map_or(&[][..], |h| &h.ribbons[..]));
                }
            }
            map.set_ribbon_pulses(shown.is_some());
            self.dirty = true;
        }
        self.session.set_focus_lit(lit);
    }

    /// Apply motion before starting a mode switch or draining lens updates.
    fn apply_view(&mut self) {
        let two_d = self.session.state().snapshot().mode == MapMode::TwoD;
        let theme = crate::repo::map_theme(self.session.state().snapshot().theme);
        let now = self.now_ms();
        let Some(map) = self.map.as_mut() else {
            return;
        };
        self.dirty |= map.set_reduced_motion(self.session.state().snapshot().reduced_motion);
        if map.renderer().theme().id != theme.id {
            map.renderer_mut().set_theme(&theme);
            self.dirty = true;
        }
        if two_d != self.mode.is_2d() {
            self.mode
                .set_2d(two_d, &mut self.camera, map.animations_mut(), now);
        }
        self.mode.update(&mut self.camera, map.animations(), now);
    }

    /// A repository is open: the camera never orbits.
    pub(super) fn repo_open(&self) -> bool {
        self.repo.open.is_some()
    }

    /// Updates are waiting for the next frame.
    pub(super) fn repo_backlog(&self) -> bool {
        self.repo.open.as_ref().is_some_and(OpenRepo::backlog)
    }

    /// Stops the repository thread at shutdown, waiting a moment so the
    /// index closes cleanly. The run in progress is cancelled; its building
    /// file is removed at the next open.
    pub(super) fn stop_repo(&mut self) {
        if let Some(r) = self.repo.open.take()
            && !r.session.shutdown(SHUTDOWN_LIMIT)
        {
            eprintln!("atlas-app: the repository thread did not stop in time");
        }
    }
}
