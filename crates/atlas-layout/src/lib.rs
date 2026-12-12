//! Atlas layout: the ground grid, size buckets and first-survey packing from
//! SDD 4.3, the rules for change for files and containers (annex and hold,
//! decision 0030), history replay and the
//! layout stability metric (story #94), the ground tile quadtree (SDD 18.5), plus a seeded synthetic city generator for the renderer gate.
//!
//! The only dependency is the workspace crate `atlas-core`, so this crate
//! compiles to WebAssembly unchanged.

pub mod districts;
pub mod grid;
pub mod growth;
pub mod history;
pub mod live;
pub mod live_container;
pub mod lock;
pub mod lock_io;
pub mod model;
pub mod pack;
pub mod replay;
pub mod resurvey;
pub mod survey;
pub mod synthetic;
pub mod tiles;

pub use districts::{
    CustomDistrict, DistrictPlan, Grouping, MAX_UNITS_WITHOUT_REGIONS, UnitRef, plan_tree,
    plan_tree_named,
};
pub use grid::{Bucket, Cell, Plot, Rect};
pub use growth::{AnnexReport, ContainerAnnexes, Growth, Rule3};
pub use history::{HistoryParams, SyntheticHistory, synthetic_history};
pub use live::{BuildError, Change, ChangeError, LiveLayout, Moved, Place};
pub use live_container::BatchReport;
pub use lock::{
    Lock, LockContainer, LockError, LockPlot, LockReason, Reconciled, parse_lock, reconcile,
    to_lock,
};
pub use model::{
    AnnexRec, City, ContainerIn, ContainerKind, ContainerRec, FileIn, Layout, Measure, NONE,
    PlotRec, Role,
};
pub use model::{Building, Container};
pub use replay::{
    GATE_PERCENT, GATE_WINDOW, Replay, ReplayError, ReplayReport, Share, StepStats, Wasted,
    WindowCount, replay,
};
pub use resurvey::{
    ANNEX_AREA_PER_MILLE, EMPTY_PER_MILLE, HELD_PER_MILLE, MAX_ANNEXES, MOVED_PER_MILLE,
    ResurveyAdvice, ResurveyPreview, advice, advice_against, commit, emptiness, moved_since,
    resurvey,
};
pub use survey::{SurveyRules, survey, survey_with};
pub use synthetic::{SyntheticCity, SyntheticParams, generate};
pub use tiles::{NO_NODE, Span, TileNode, TileTree};
