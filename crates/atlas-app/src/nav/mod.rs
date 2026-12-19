//! Navigation and location (#129, SDD 10, 17.2, 4.2, 4.4).
//!
//! Rust answers "where is the camera" in code terms ([`locate`]) and moves
//! it on request: fly to a node, jump to a zoom level, up one level, into a
//! node, fit everything, turn to a heading, pan, and back and forward
//! through visited places ([`history`]). The breadcrumb, zoom ladder,
//! minimap, inspector rows and keys are thin callers of the commands here.
//!
//! The [`Navigator`] is owned by the session on the main thread. It never
//! waits: a command computes its target pose (a few level-function
//! evaluations at most) and starts a [`flight::Flight`]; each frame advances
//! the flight before drawing. Any camera input from the user cancels it.
//! Nothing here needs a renderer: with `--no-map` the camera, the layout and
//! the scene data still exist.

pub mod auto_tilt;
pub mod flight;
pub mod history;
pub mod level;
pub mod locate;
pub mod pose;
pub mod target;
pub mod world;

use std::sync::Arc;

use atlas_api::{ApiError, ErrorCode, NavTarget, NodeId};
use atlas_render::MapCamera;
use atlas_scene::{SceneData, ZoomLevel, ZoomState, opening_level};
use glam::DVec2;

use crate::layout::PxRect;
use crate::session::NodeLookup;
use auto_tilt::TiltCurve;
use flight::Flight;
use history::{Place, RestWatch, ViewHistory};
use level::{Levels, from_api};
use locate::Located;
use pose::Pose;
use target::{Focus, centre_ground, pose_for_level, pose_for_rect};
use world::{NavWorld, Slot, world_rect};

/// A navigation command from the interface (story #129).
#[derive(Clone, Debug, PartialEq)]
pub enum NavCommand {
    FlyTo(NavTarget),
    JumpToLevel(atlas_api::ZoomLevel),
    GoUp,
    ZoomInto(NodeId),
    FitAll,
    /// Radians clockwise from north.
    SetHeading(f64),
    /// A ground point, cells; moves at once, without a flight.
    PanTo([f64; 2]),
    HistoryBack,
    HistoryForward,
    /// Brings a node on screen for a search preview (#466): when its
    /// centre is outside the visible map, the camera flies there at its
    /// distance, heading and tilt; when it is on screen, nothing moves. Not
    /// a place in the history. The pose before the first such flight is
    /// kept for [`NavCommand::EndPreview`].
    Reveal(NodeId),
    /// The search preview ended (#466). With `restore`, the camera flies
    /// back to where it was before the preview first moved it (Esc); without,
    /// it stays (Enter commits with a navigation of its own). Not a place in
    /// the history either way.
    EndPreview {
        restore: bool,
    },
}

/// What the main thread lends navigation for one call.
pub struct NavCtx<'a> {
    pub camera: &'a mut MapCamera,
    /// The visible map area in physical pixels of the camera's surface
    /// (the whole surface when empty).
    pub view: PxRect,
    pub now_ms: f64,
    /// The level the map's renderer has in force, when one runs.
    pub map_level: Option<ZoomLevel>,
    /// The ground "fit everything" frames when no repository is laid out
    /// (the demo city).
    pub bounds: (DVec2, DVec2),
}

/// Why a flight runs: a history step does not record a new place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Navigate,
    History,
}

/// What [`Navigator::command`] asks of the session afterwards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// A history step restores this selection.
    pub restore_selection: Option<Option<NodeId>>,
}

/// The navigation state of one window.
#[derive(Default)]
pub struct Navigator {
    flight: Option<(Flight, Purpose)>,
    reduced_motion: bool,
    history: ViewHistory,
    rest: RestWatch,
    world: Option<Arc<NavWorld>>,
    levels: Option<Levels>,
    /// The level in force when no renderer keeps one (`--no-map`).
    zoom: Option<ZoomState>,
    /// Tilt follows zoom (#133): the curve flights land on, while the user
    /// has not set the tilt by hand. Set by the shell each frame.
    auto_tilt: Option<TiltCurve>,
    /// The curve last computed, the city it was for (held, so another
    /// city can never share its address) and the rest it depends on.
    curve: Option<(Arc<NavWorld>, CurveKey, Option<TiltCurve>)>,
    /// The median file width of that city: the one pass over every file,
    /// kept while only the view changes (a window resize).
    median: Option<(Arc<NavWorld>, Option<f64>)>,
    /// Where the camera was before a search preview first moved it (#466);
    /// forgotten when the preview ends, the user moves or a navigation
    /// starts.
    preview_home: Option<Pose>,
}

/// What the tilt curve depends on besides the city: the view and the lens
/// of the camera.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CurveKey {
    viewport: DVec2,
    fov_y: f64,
    view: PxRect,
}

fn no_repository() -> ApiError {
    ApiError::new(ErrorCode::NoRepository, "no repository is open")
}

fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "no such node in this repository")
}

impl Navigator {
    /// The city as laid out now. The history is kept: places are poses.
    pub fn set_world(&mut self, world: Arc<NavWorld>) {
        let floor = opening_level(world.file_count());
        if let Some(l) = self.levels.as_mut() {
            l.floor = floor;
        }
        if let Some(z) = self.zoom.as_mut() {
            z.set_floor(floor);
        }
        self.world = Some(world);
    }

    /// The tilt-follows-zoom curve for the city as laid out now, seen by
    /// `camera` in `view`; computed again only when one of them changes.
    /// `None` with no city.
    pub fn tilt_curve(&mut self, camera: &MapCamera, view: PxRect) -> Option<TiltCurve> {
        let world = self.world.as_ref()?;
        let key = CurveKey {
            viewport: camera.viewport,
            fov_y: camera.fov_y,
            view,
        };
        if let Some((w, k, c)) = &self.curve
            && Arc::ptr_eq(w, world)
            && *k == key
        {
            return *c;
        }
        let median = match &self.median {
            Some((w, m)) if Arc::ptr_eq(w, world) => *m,
            _ => {
                let m = auto_tilt::median_file_width(world);
                self.median = Some((Arc::clone(world), m));
                m
            }
        };
        let c = median.and_then(|m| TiltCurve::for_world(world, m, camera, view));
        self.curve = Some((Arc::clone(world), key, c));
        c
    }

    /// The curve flights land on (#133), or `None` once the user set the
    /// tilt by hand.
    pub fn set_auto_tilt(&mut self, curve: Option<TiltCurve>) {
        self.auto_tilt = curve;
    }

    /// The scene data the map shows now (from a scene snapshot).
    pub fn set_scene(&mut self, data: Arc<SceneData>) {
        let floor = self.floor();
        self.levels = Some(Levels { data, floor });
    }

    /// Another repository: forget the city, the scene and the history.
    pub fn clear(&mut self) {
        *self = Navigator {
            reduced_motion: self.reduced_motion,
            ..Navigator::default()
        };
    }

    /// A running flight lands on the next frame. New ones land in `fly`.
    pub fn set_reduced_motion(&mut self, on: bool) {
        self.reduced_motion = on;
    }

    #[must_use]
    pub fn world(&self) -> Option<&Arc<NavWorld>> {
        self.world.as_ref()
    }

    #[must_use]
    pub fn history(&self) -> &ViewHistory {
        &self.history
    }

    /// The project's opening level (SDD 4.2).
    pub(crate) fn floor(&self) -> ZoomLevel {
        self.world
            .as_ref()
            .map_or(ZoomLevel::Systems, |w| opening_level(w.file_count()))
    }

    /// A flight is in progress: the loop must keep drawing.
    #[must_use]
    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }

    /// The flight's end pose, if one runs.
    #[must_use]
    pub fn destination(&self) -> Option<Pose> {
        self.flight.map(|(f, _)| f.to)
    }

    /// The zoom level in force: the renderer's, else the level function's
    /// on the scene, else the opening level.
    pub fn level(&mut self, camera: &MapCamera, map_level: Option<ZoomLevel>) -> ZoomLevel {
        if let Some(l) = map_level {
            return l;
        }
        let floor = self.floor();
        let Some(levels) = &self.levels else {
            return floor;
        };
        let probe = levels.probe(camera);
        let zoom = self.zoom.get_or_insert_with(|| ZoomState::new(floor));
        // No cross-fade without a renderer: no minimum stay either.
        zoom.update(&probe, 0.0, 0.0)
    }

    /// The nodes under the centre of the visible map.
    #[must_use]
    pub fn locate(&self, camera: &MapCamera, view: PxRect) -> Located {
        self.world
            .as_ref()
            .map_or_else(Located::default, |w| locate::locate(camera, view, w))
    }

    /// The user moved the camera at `now_ms`; `before` is the camera before
    /// that input. Cancels any flight at once.
    pub fn user_moved(&mut self, before: &MapCamera, now_ms: f64, selection: Option<NodeId>) {
        self.settle_rest(before, now_ms, selection);
        self.flight = None;
        self.preview_home = None;
        self.rest.moved(Pose::of(before), now_ms);
    }

    /// Records the place a finished manual move rested at, if it is one.
    pub fn settle_rest(&mut self, camera: &MapCamera, now_ms: f64, selection: Option<NodeId>) {
        if self.rest.rested(camera, now_ms) {
            self.history.record(Place {
                pose: Pose::of(camera),
                selection,
            });
        }
    }

    /// The selection changed to `selection` with the camera at `camera`:
    /// a new place. `before` is the selection it replaced.
    pub fn selection_changed(
        &mut self,
        camera: &MapCamera,
        before: Option<NodeId>,
        selection: Option<NodeId>,
    ) {
        let pose = self.destination().unwrap_or_else(|| Pose::of(camera));
        self.history.start_at(Place {
            pose,
            selection: before,
        });
        self.history.record(Place { pose, selection });
    }

    /// Advances the flight to `ctx.now_ms` and writes it into the camera;
    /// records the place a flight or a rest ended at. Returns whether the
    /// camera moved.
    pub fn frame(&mut self, ctx: &mut NavCtx<'_>, selection: Option<NodeId>) -> bool {
        let Some((flight, purpose)) = self.flight else {
            self.settle_rest(ctx.camera, ctx.now_ms, selection);
            return false;
        };
        let (pose, done) = if self.reduced_motion {
            (flight.to, true)
        } else {
            flight.at(ctx.now_ms)
        };
        pose.apply(ctx.camera);
        if done {
            self.flight = None;
            if purpose == Purpose::Navigate {
                self.history.record(Place {
                    pose: Pose::of(ctx.camera),
                    selection,
                });
            }
        }
        true
    }

    /// Starts a flight from the camera to `to`.
    fn fly(&mut self, ctx: &mut NavCtx<'_>, to: Pose, purpose: Purpose, sel: Option<NodeId>) {
        let here = Pose::of(ctx.camera);
        let mut to = to.clamped(&here);
        // Tilt follows zoom (#133) for a navigation in 3D whose target kept
        // the camera's tilt; a pose that chose its own (Code's facade view,
        // a lower tilt for the level check) keeps it, and so does a step
        // back to a place already visited.
        if purpose == Purpose::Navigate
            && let Some(curve) = self.auto_tilt
            && ctx.camera.projection == atlas_render::Projection::Perspective
            && (to.tilt - here.tilt).abs() <= 1e-9
        {
            let tilt = curve.tilt_for(to.distance).clamp(0.0, pose::MAX_TILT);
            to = auto_tilt::retilt(to, tilt, ctx.camera, ctx.view);
        }
        // A navigation cut short by another still visited its place.
        if let Some((cut, Purpose::Navigate)) = self.flight
            && purpose == Purpose::Navigate
        {
            self.history.record(Place {
                pose: cut.to,
                selection: sel.clone(),
            });
        }
        if purpose == Purpose::Navigate {
            self.preview_home = None;
            self.history.start_at(Place {
                pose: here,
                selection: sel.clone(),
            });
        }
        self.rest.reset();
        self.flight = Some((Flight::new(here, to, ctx.now_ms), purpose));
        // A zero-length flight is over at once.
        self.frame(ctx, sel);
    }

    /// The entry of the city `id` names and whether it is a symbol (whose
    /// file is the entry).
    fn slot_of(&self, id: &NodeId, lookup: &dyn NodeLookup) -> Result<(Slot, bool), ApiError> {
        let world = self.world.as_ref().ok_or_else(no_repository)?;
        let core = id.parse()?;
        if let Some(slot) = world.find(core) {
            return Ok((slot, false));
        }
        // A symbol: frame its file. Until the index is ready the graph
        // knows no symbol: the node is not found.
        let file = lookup.file_of(id).ok().flatten().ok_or_else(not_found)?;
        let slot = world.find(file).ok_or_else(not_found)?;
        Ok((slot, true))
    }

    /// The pose for `level` around `focus`.
    fn level_pose(&self, level: ZoomLevel, focus: &Focus, ctx: &NavCtx<'_>) -> Option<Pose> {
        let world = self.world.as_ref()?;
        let (pose, _) = pose_for_level(
            level,
            world,
            self.levels.as_ref(),
            focus,
            ctx.camera,
            ctx.view,
        );
        Some(pose)
    }

    /// The pose that frames the whole city (or `ctx.bounds` without one),
    /// at the project's opening level (SDD 4.2: under 30 files opens at
    /// Files, a single file at Symbols).
    /// While tilt follows zoom (#133) the pose is at the curve's tilt for
    /// its distance, unless the opening level chose a tilt of its own.
    #[must_use]
    pub fn fit_pose(&self, ctx: &NavCtx<'_>) -> Pose {
        let mut pose = self.fit_pose_as_is(ctx);
        if let Some(curve) = self.auto_tilt
            && ctx.camera.projection == atlas_render::Projection::Perspective
            && (pose.tilt - ctx.camera.tilt).abs() <= 1e-9
        {
            let tilt = curve.tilt_for(pose.distance).clamp(0.0, pose::MAX_TILT);
            pose = auto_tilt::retilt(pose, tilt, ctx.camera, ctx.view);
        }
        pose
    }

    fn fit_pose_as_is(&self, ctx: &NavCtx<'_>) -> Pose {
        let Some(world) = &self.world else {
            let (min, max) = ctx.bounds;
            return pose_for_rect(min, max, ctx.camera, ctx.view);
        };
        let (min, max) = world_rect(world.city_rect());
        let fit = pose_for_rect(min, max, ctx.camera, ctx.view);
        let floor = self.floor();
        if floor == ZoomLevel::Systems {
            return fit;
        }
        let focus = Focus::at(world, (min + max) * 0.5);
        self.level_pose(floor, &focus, ctx).unwrap_or(fit)
    }

    /// The focus at the centre of the visible map, else the city's centre.
    fn centre_focus(&self, ctx: &NavCtx<'_>) -> Option<Focus> {
        let world = self.world.as_ref()?;
        let p = centre_ground(ctx.camera, ctx.view).unwrap_or_else(|| {
            let (min, max) = world_rect(world.city_rect());
            (min + max) * 0.5
        });
        Some(Focus::at(world, p))
    }

    /// Applies one command. `selection` is the current selection. Never
    /// waits; a flight starts and is advanced by [`Navigator::frame`].
    pub fn command(
        &mut self,
        command: &NavCommand,
        ctx: &mut NavCtx<'_>,
        selection: Option<NodeId>,
        lookup: &dyn NodeLookup,
    ) -> Result<Outcome, ApiError> {
        self.settle_rest(ctx.camera, ctx.now_ms, selection.clone());
        let nav = Purpose::Navigate;
        match command {
            NavCommand::FlyTo(target) => {
                let (slot, symbol) = self.slot_of(&target.node, lookup)?;
                let pose = match target.level {
                    Some(l) => self.node_level_pose(slot, from_api(l), ctx),
                    None => self.node_pose(slot, symbol, false, ctx),
                };
                self.fly(ctx, pose, nav, selection);
            }
            NavCommand::ZoomInto(node) => {
                let (slot, symbol) = self.slot_of(node, lookup)?;
                let pose = self.node_pose(slot, symbol, true, ctx);
                self.fly(ctx, pose, nav, selection);
            }
            NavCommand::JumpToLevel(level) => {
                let focus = self.centre_focus(ctx).ok_or_else(no_repository)?;
                let pose = self
                    .level_pose(from_api(*level), &focus, ctx)
                    .ok_or_else(no_repository)?;
                self.fly(ctx, pose, nav, selection);
            }
            NavCommand::GoUp => {
                let focus = self.centre_focus(ctx).ok_or_else(no_repository)?;
                let now = self.level(ctx.camera, ctx.map_level);
                // At the top (or the project's opening level) there is no
                // level up: nothing happens.
                if let Some(up) = now.coarser().filter(|&u| u >= self.floor()) {
                    let pose = self.level_pose(up, &focus, ctx).ok_or_else(no_repository)?;
                    self.fly(ctx, pose, nav, selection);
                }
            }
            NavCommand::FitAll => {
                let pose = self.fit_pose(ctx);
                self.fly(ctx, pose, nav, selection);
            }
            NavCommand::SetHeading(heading) => {
                if !heading.is_finite() {
                    return Err(ApiError::new(
                        ErrorCode::Refused,
                        "the heading is not a number",
                    ));
                }
                let mut pose = Pose::of(ctx.camera);
                pose.heading = *heading;
                self.fly(ctx, pose, nav, selection);
            }
            NavCommand::Reveal(node) => {
                let (slot, _) = self.slot_of(node, lookup)?;
                let world = self.world.as_ref().ok_or_else(no_repository)?;
                if let Some(r) = world.rect(slot) {
                    let (min, max) = world_rect(r);
                    let mut moved = *ctx.camera;
                    if crate::session::focus::keep_in_view(&mut moved, ctx.view, (min + max) * 0.5)
                    {
                        // A navigation cut short by the preview still
                        // visited its place, and home is where it was going.
                        let going = match self.flight {
                            Some((cut, Purpose::Navigate)) => {
                                self.history.record(Place {
                                    pose: cut.to,
                                    selection: selection.clone(),
                                });
                                Some(cut.to)
                            }
                            _ => None,
                        };
                        // Mid-flight from an earlier preview, home is kept.
                        let home = *self
                            .preview_home
                            .get_or_insert(going.unwrap_or_else(|| Pose::of(ctx.camera)));
                        self.fly(ctx, Pose::of(&moved), Purpose::History, selection);
                        self.preview_home = Some(home);
                    }
                }
            }
            NavCommand::EndPreview { restore } => {
                if let Some(home) = self.preview_home.take()
                    && *restore
                {
                    self.fly(ctx, home, Purpose::History, selection);
                }
            }
            NavCommand::PanTo([x, y]) => {
                let centre = DVec2::new(*x, *y);
                if !centre.is_finite() {
                    return Err(ApiError::new(
                        ErrorCode::Refused,
                        "the centre is not a number",
                    ));
                }
                // Like a drag: no flight, and a place once it rests.
                self.user_moved(&ctx.camera.clone(), ctx.now_ms, selection);
                ctx.camera.target = centre;
            }
            NavCommand::HistoryBack | NavCommand::HistoryForward => {
                // Where the view is: a navigation in flight has reached its
                // place (it is recorded, as when cut short by another); a
                // manual move not yet recorded is a place of its own, so the
                // last place visited is not skipped.
                let here = match self.flight.take() {
                    Some((cut, Purpose::Navigate)) => {
                        let p = Place {
                            pose: cut.to,
                            selection,
                        };
                        self.history.record(p.clone());
                        p
                    }
                    // A history step in flight: its place is already current.
                    Some((cut, Purpose::History)) => Place {
                        pose: cut.to,
                        selection,
                    },
                    None => {
                        let p = Place {
                            pose: Pose::of(ctx.camera),
                            selection,
                        };
                        self.history.record(p.clone());
                        p
                    }
                };
                let to = if *command == NavCommand::HistoryBack {
                    self.history.back(here)
                } else {
                    self.history.forward(here)
                };
                if let Some(place) = to {
                    self.fly(ctx, place.pose, Purpose::History, place.selection.clone());
                    return Ok(Outcome {
                        restore_selection: Some(place.selection),
                    });
                }
            }
        }
        Ok(Outcome::default())
    }

    /// Where flying to an entry lands. A district frames at Modules, a
    /// module at Files, a file at Symbols (its whole plot inside the
    /// visible map), a region as a whole. `into` (zoom into) takes a file
    /// that is already at Symbols or finer, and any symbol, to Code.
    fn node_pose(&mut self, slot: Slot, symbol: bool, into: bool, ctx: &NavCtx<'_>) -> Pose {
        let level = match slot {
            Slot::Region(_) => {
                let world = self.world.as_ref().expect("slot_of checked");
                let r = world.rect(slot).unwrap_or_else(|| world.city_rect());
                let (min, max) = world_rect(r);
                return pose_for_rect(min, max, ctx.camera, ctx.view);
            }
            Slot::District(_) => ZoomLevel::Modules,
            Slot::Module(_) => ZoomLevel::Files,
            Slot::File(_) => {
                let deep =
                    into && (symbol || self.level(ctx.camera, ctx.map_level) >= ZoomLevel::Symbols);
                if deep {
                    ZoomLevel::Code
                } else {
                    ZoomLevel::Symbols
                }
            }
        };
        self.node_level_pose(slot, level, ctx)
    }

    /// The pose for `level` on an entry: a level at or finer than the
    /// entry's frames the entry itself; a coarser one frames the container
    /// of that level that holds it.
    fn node_level_pose(&self, slot: Slot, level: ZoomLevel, ctx: &NavCtx<'_>) -> Pose {
        let world = self.world.as_ref().expect("slot_of checked");
        let focus = Focus::on(world, slot);
        self.level_pose(level, &focus, ctx)
            .unwrap_or_else(|| Pose::of(ctx.camera))
    }
}

#[cfg(test)]
mod tests;
