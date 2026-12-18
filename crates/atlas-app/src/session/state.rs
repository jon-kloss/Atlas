//! [`SessionState`]: the main thread's copy of the mirrored state (#124).
//! Pure: every setter returns the event to publish when the value really
//! changed, and `None` when it did not.

use atlas_api::{
    ApiEvent, CameraSummary, ChangedFiles, DockedSizes, DropState, History, IndexState, LensId,
    Links, LiveUpdates, Location, MapInsets, MapMode, NodeId, NodeRef, RepoInfo, Snapshot, Theme,
    TimeWindow,
};

/// The session state, owned by the main thread. Its fields are the
/// [`Snapshot`]'s (without `seq`, which the event hub stamps).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionState {
    s: Snapshot,
}

macro_rules! setter {
    ($(#[$doc:meta])* $name:ident, $field:ident: $ty:ty, $variant:ident) => {
        $(#[$doc])*
        pub fn $name(&mut self, $field: $ty) -> Option<ApiEvent> {
            if self.s.$field == $field {
                return None;
            }
            self.s.$field = $field.clone();
            Some(ApiEvent::$variant { $field })
        }
    };
}

impl SessionState {
    /// The default state with the start-up theme (`--theme`, #126).
    pub fn with_theme(theme: Theme) -> Self {
        Self {
            s: Snapshot {
                theme,
                ..Snapshot::default()
            },
        }
    }

    /// The state as a snapshot with `seq` 0.
    pub fn snapshot(&self) -> &Snapshot {
        &self.s
    }

    setter!(set_repo, repo: Option<RepoInfo>, RepoChanged);
    setter!(set_index, index: IndexState, IndexChanged);
    setter!(set_selection, selection: Option<NodeRef>, SelectionChanged);
    setter!(set_hover, hover: Option<NodeRef>, HoverChanged);
    setter!(
        /// The building with the keyboard focus on the map (#132).
        set_focus, focus: Option<NodeRef>, FocusChanged
    );

    pub fn set_location(&mut self, location: Location) -> Option<ApiEvent> {
        if self.s.location == location {
            return None;
        }
        self.s.location = location.clone();
        Some(ApiEvent::LocationChanged {
            location: Box::new(location),
        })
    }
    setter!(
        /// Exact comparison; the main thread throttles camera events with
        /// [`super::camera::CameraThrottle`] before calling this.
        set_camera, camera: CameraSummary, CameraChanged
    );
    setter!(set_lens, lens: LensId, LensChanged);
    setter!(set_time_window, time_window: TimeWindow, TimeWindowChanged);
    setter!(set_mode, mode: MapMode, ModeChanged);
    setter!(set_theme, theme: Theme, ThemeChanged);
    setter!(set_reduced_motion, reduced_motion: bool, ReducedMotionChanged);
    setter!(set_low_power, low_power: bool, LowPowerChanged);
    setter!(
        /// Panels' reach in CSS pixels (#127), capped by the session
        /// ([`crate::insets::cap`]).
        set_insets, insets: MapInsets, InsetsChanged
    );
    setter!(
        /// The docked columns' wanted widths (#128), clamped by the
        /// session ([`crate::layout::clamp_docked`]).
        set_docked, docked: DockedSizes, DockedSizesChanged
    );
    setter!(set_changed_files, changed_files: ChangedFiles, FilesChanged);
    setter!(set_layout_generation, layout_generation: u32, LayoutChanged);
    setter!(set_live_updates, live_updates: LiveUpdates, LiveUpdatesChanged);
    setter!(
        /// The connections of the open repository (#422).
        set_links, links: Links, LinksChanged
    );
    setter!(
        /// The git history of the open repository (#443).
        set_history, history: History, HistoryChanged
    );
    setter!(set_drop, drop: DropState, DropChanged);
    setter!(
        /// The files with unsaved edits in the code panel (#144), sorted.
        set_unsaved, unsaved: Vec<NodeId>, UnsavedChanged
    );
    setter!(
        /// Counts close requests held back for unsaved edits (#144).
        set_close_request, close_request: u32, CloseRequested
    );
    setter!(
        /// What is lit on the map (#348).
        set_highlight, highlight: Option<atlas_api::Highlight>, HighlightChanged
    );
    setter!(
        /// The focus and its Possible toggle (#536).
        set_focus_links, focus_links: atlas_api::FocusLinks, FocusLinksChanged
    );

    /// A request to show code at a line (#528). Always an event: `seq`
    /// rises with each, so the same line asked twice opens again.
    pub fn request_code(&mut self, node: NodeId, file: NodeRef, line: u32) -> ApiEvent {
        let seq = self
            .s
            .code_request
            .as_ref()
            .map_or(1, |r| r.seq.wrapping_add(1));
        let code_request = Some(atlas_api::CodeRequest {
            node,
            file,
            line,
            seq,
        });
        self.s.code_request = code_request.clone();
        ApiEvent::CodeRequested { code_request }
    }

    /// The frame rate to show (#136); `None` hides it.
    pub fn set_frame_rate(&mut self, fps: Option<f32>) -> Option<ApiEvent> {
        if self.s.frame_rate == fps {
            return None;
        }
        self.s.frame_rate = fps;
        Some(ApiEvent::FrameStats { fps })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_api::{IndexPhase, NodeKind, ZoomLevel};

    fn node(n: u64) -> NodeRef {
        NodeRef {
            id: NodeId::from(atlas_core::NodeId(n)),
            kind: NodeKind::File,
            name: format!("f{n}"),
            path: None,
        }
    }

    /// Calls `set` with `value` twice: one event, then none; the snapshot
    /// follows `apply`.
    fn once<T: Clone>(set: impl Fn(&mut SessionState, T) -> Option<ApiEvent>, value: T) {
        let mut state = SessionState::default();
        let event = set(&mut state, value.clone()).expect("a change publishes an event");
        let mut mirror = Snapshot::default();
        mirror.apply(&event);
        assert_eq!(&mirror, state.snapshot());
        assert_eq!(set(&mut state, value), None, "no change, no event");
        assert_eq!(&mirror, state.snapshot());
    }

    #[test]
    fn code_requests_bump_seq_even_for_the_same_line() {
        let mut state = SessionState::default();
        let mut mirror = Snapshot::default();
        for want in 1..=3 {
            let e = state.request_code(node(1).id, node(1), 7);
            mirror.apply(&e);
            assert_eq!(state.snapshot().code_request.as_ref().unwrap().seq, want);
            assert_eq!(&mirror, state.snapshot());
        }
    }

    #[test]
    fn each_setter_publishes_once_per_change() {
        once(
            SessionState::set_repo,
            Some(RepoInfo {
                name: "r".into(),
                branch: None,
                detached_at: None,
                root_label: "r".into(),
                levels: RepoInfo::all_levels(),
                git: atlas_api::GitState::Full,
            }),
        );
        once(
            SessionState::set_index,
            IndexState {
                phase: IndexPhase::Indexing,
                ..IndexState::default()
            },
        );
        once(SessionState::set_frame_rate, Some(59.5));
        once(
            SessionState::set_drop,
            DropState {
                hover: true,
                ..DropState::default()
            },
        );
        once(SessionState::set_unsaved, vec![node(4).id]);
        once(SessionState::set_close_request, 1);
        once(SessionState::set_selection, Some(node(1)));
        once(SessionState::set_hover, Some(node(2)));
        once(SessionState::set_focus, Some(node(3)));
        once(
            SessionState::set_location,
            Location {
                level: ZoomLevel::Code,
                ..Location::default()
            },
        );
        once(
            SessionState::set_camera,
            CameraSummary {
                heading: 1.0,
                ..CameraSummary::default()
            },
        );
        once(SessionState::set_lens, LensId::Size);
        once(SessionState::set_mode, MapMode::TwoD);
        once(SessionState::set_theme, Theme::Blueprint);
        once(SessionState::set_reduced_motion, true);
        once(SessionState::set_low_power, true);
        once(
            SessionState::set_insets,
            MapInsets {
                right: 420,
                ..MapInsets::default()
            },
        );
        once(
            SessionState::set_docked,
            DockedSizes {
                left: 352,
                right: 0,
            },
        );
    }

    #[test]
    fn setting_the_current_value_publishes_nothing() {
        let mut state = SessionState::default();
        assert_eq!(state.set_lens(LensId::Structure), None);
        assert_eq!(state.set_selection(None), None);
        assert_eq!(state.set_mode(MapMode::ThreeD), None);
        assert_eq!(state.set_theme(Theme::Night), None);
        assert_eq!(state.set_low_power(false), None);
        assert_eq!(state.set_insets(MapInsets::default()), None);
        assert_eq!(state.set_docked(DockedSizes::default()), None);
        assert_eq!(state.set_location(Location::default()), None);
        assert_eq!(state, SessionState::default());
    }

    #[test]
    fn changing_back_publishes_again() {
        let mut state = SessionState::default();
        assert!(state.set_selection(Some(node(1))).is_some());
        assert!(state.set_selection(Some(node(2))).is_some());
        assert_eq!(
            state.set_selection(None),
            Some(ApiEvent::SelectionChanged { selection: None })
        );
    }

    #[test]
    fn starts_with_the_given_theme() {
        let mut state = SessionState::with_theme(Theme::Blueprint);
        assert_eq!(state.snapshot().theme, Theme::Blueprint);
        assert_eq!(
            state.snapshot(),
            &Snapshot {
                theme: Theme::Blueprint,
                ..Snapshot::default()
            }
        );
        // Setting the same theme is no change; the other one is.
        assert_eq!(state.set_theme(Theme::Blueprint), None);
        assert!(state.set_theme(Theme::Night).is_some());
    }
}
