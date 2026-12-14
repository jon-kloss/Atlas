//! Index progress as the interface sees it (SDD 17.3 "Indexing": a status
//! line names the stage and a count). Pure: driver events in, the
//! [`IndexState`] to publish out, throttled to [`MAX_UPDATES_PER_SEC`].

use atlas_api::{IndexError, IndexPhase, IndexStage, IndexState};
use atlas_index::{IndexEvent, LinkEvent, LinkPass, Stage};

use super::pipeline::PipelineEvent;

/// Most progress-only updates a second (#125). A change of phase, stage or
/// error is published at once.
pub const MAX_UPDATES_PER_SEC: f64 = 10.0;

const MIN_GAP_MS: f64 = 1000.0 / MAX_UPDATES_PER_SEC;

fn count(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The stage the status line names for a driver stage. Listing and writing
/// the files are stage 1 (Walk); first-commit times are the data of stage 2
/// (Place).
#[must_use]
pub fn stage_of(stage: Stage) -> IndexStage {
    match stage {
        Stage::Walk | Stage::Write => IndexStage::Walk,
        Stage::History => IndexStage::Place,
        Stage::Parse => IndexStage::Parse,
    }
}

fn rank(stage: IndexStage) -> u8 {
    match stage {
        IndexStage::Walk => 0,
        IndexStage::Place => 1,
        IndexStage::Parse => 2,
        IndexStage::Resolve => 3,
        IndexStage::Measure => 4,
        _ => 5,
    }
}

/// The index state of one repository and what was last published.
#[derive(Debug, Default)]
pub struct Progress {
    state: IndexState,
    published: Option<IndexState>,
    last_ms: Option<f64>,
}

impl Progress {
    #[must_use]
    pub fn state(&self) -> &IndexState {
        &self.state
    }

    /// A run starts: `Indexing`, stage Walk, no counts.
    pub fn start(&mut self) {
        self.state = IndexState {
            phase: IndexPhase::Indexing,
            stage: Some(IndexStage::Walk),
            ..IndexState::default()
        };
    }

    /// Takes one driver event. History and parse run side by side: the
    /// status line names the furthest stage started, and counts of an
    /// earlier stage no longer show once a later one runs.
    pub fn event(&mut self, event: &IndexEvent) {
        let s = &mut self.state;
        let is_current = |s: &IndexState, stage: IndexStage| match s.stage {
            Some(cur) => rank(stage) >= rank(cur),
            None => true,
        };
        match event {
            IndexEvent::StageStarted(stage) => {
                let stage = stage_of(*stage);
                if s.stage != Some(stage) && is_current(s, stage) {
                    s.stage = Some(stage);
                    s.done = 0;
                    s.total = None;
                }
            }
            IndexEvent::Progress { stage, done, total } => {
                let stage = stage_of(*stage);
                if s.stage == Some(stage) {
                    s.done = count(*done);
                    s.total = total.map(count);
                }
            }
            IndexEvent::FilesReady { files, .. } => {
                if s.stage == Some(IndexStage::Walk) {
                    s.done = count(*files);
                    s.total = Some(count(*files));
                }
            }
            IndexEvent::SymbolsReady { files, .. } => {
                if s.stage == Some(IndexStage::Parse) {
                    s.done = s.done.max(count(*files));
                }
            }
            IndexEvent::OrderReady { .. } | IndexEvent::Finished(_) | IndexEvent::Failed(_) => {}
            // Live updates (#141): the driver calls `updating` and `ready`.
            IndexEvent::Updating { .. } | IndexEvent::Changed(_) | IndexEvent::Updated => {}
        }
    }

    /// Takes one pipeline event (#422): the cold index's as [`Self::event`],
    /// then the resolve stage ("connections"), whose count is its resolve
    /// pass (the read pass before it shows the stage with no count), then
    /// the measure stage.
    pub fn pipeline_event(&mut self, event: &PipelineEvent) {
        match event {
            PipelineEvent::Index(e) => self.event(e),
            PipelineEvent::Links(e) => self.link_event(e),
            PipelineEvent::Measuring => self.enter(IndexStage::Measure),
        }
    }

    fn enter(&mut self, stage: IndexStage) {
        let s = &mut self.state;
        if s.stage != Some(stage) && s.stage.is_none_or(|cur| rank(stage) >= rank(cur)) {
            s.stage = Some(stage);
            s.done = 0;
            s.total = None;
        }
    }

    fn link_event(&mut self, event: &LinkEvent) {
        match event {
            LinkEvent::Started { .. } => self.enter(IndexStage::Resolve),
            LinkEvent::Progress { pass, done, total } => {
                self.enter(IndexStage::Resolve);
                let s = &mut self.state;
                if *pass == LinkPass::Resolve && s.stage == Some(IndexStage::Resolve) {
                    s.done = count(*done);
                    s.total = Some(count(*total));
                }
            }
            LinkEvent::Finished(_) | LinkEvent::Failed(_) => {}
        }
    }

    /// The index is ready: `files` in the city, `parse_problems` files
    /// parsed with errors.
    pub fn ready(&mut self, files: u64, parse_problems: u64) {
        self.state = IndexState {
            phase: IndexPhase::Ready,
            stage: None,
            done: count(files),
            total: None,
            parse_problems: count(parse_problems),
            error: None,
        };
    }

    /// A change on disk is being indexed (#141): `Updating`, the counts of
    /// the ready index kept and any earlier error cleared.
    pub fn updating(&mut self) {
        self.state.phase = IndexPhase::Updating;
        self.state.stage = None;
        self.state.error = None;
    }

    /// The live updates are all shown: `Ready` with the counts kept, unless
    /// an error came meanwhile.
    pub fn settled(&mut self) {
        if self.state.phase == IndexPhase::Updating {
            self.state.phase = IndexPhase::Ready;
        }
    }

    /// Indexing stopped with `message`; the details are in `log_path`.
    pub fn error(&mut self, message: String, log_path: Option<String>) {
        self.state.phase = IndexPhase::Error;
        self.state.error = Some(IndexError { message, log_path });
    }

    /// The state to publish at `now_ms`, if any: at once when the phase,
    /// stage or error changed, else at most [`MAX_UPDATES_PER_SEC`] times a
    /// second.
    pub fn take(&mut self, now_ms: f64) -> Option<IndexState> {
        if self.published.as_ref() == Some(&self.state) {
            return None;
        }
        let urgent = match &self.published {
            None => true,
            Some(p) => {
                p.phase != self.state.phase
                    || p.stage != self.state.stage
                    || p.error != self.state.error
            }
        };
        let due = self.last_ms.is_none_or(|t| now_ms - t >= MIN_GAP_MS);
        if urgent || due {
            self.published = Some(self.state.clone());
            self.last_ms = Some(now_ms);
            return self.published.clone();
        }
        None
    }

    /// When a held-back update is due, ms on the caller's clock.
    #[must_use]
    pub fn deadline(&self) -> Option<f64> {
        if self.published.as_ref() == Some(&self.state) {
            return None;
        }
        Some(self.last_ms.map_or(0.0, |t| t + MIN_GAP_MS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(stage: Stage, done: u64) -> IndexEvent {
        IndexEvent::Progress {
            stage,
            done,
            total: Some(100),
        }
    }

    #[test]
    fn stages_map_to_the_sdd_numbering() {
        assert_eq!(stage_of(Stage::Walk), IndexStage::Walk);
        assert_eq!(stage_of(Stage::Write), IndexStage::Walk);
        assert_eq!(stage_of(Stage::History), IndexStage::Place);
        assert_eq!(stage_of(Stage::Parse), IndexStage::Parse);
    }

    #[test]
    fn the_furthest_stage_is_named() {
        let mut p = Progress::default();
        p.start();
        p.event(&IndexEvent::StageStarted(Stage::Walk));
        p.event(&progress(Stage::Walk, 5));
        assert_eq!(p.state().done, 5);
        p.event(&IndexEvent::StageStarted(Stage::History));
        p.event(&IndexEvent::StageStarted(Stage::Parse));
        assert_eq!(p.state().stage, Some(IndexStage::Parse));
        assert_eq!(p.state().done, 0);
        // History reports while parse runs: the line stays on parse.
        p.event(&progress(Stage::History, 50));
        p.event(&IndexEvent::StageStarted(Stage::History));
        assert_eq!(p.state().stage, Some(IndexStage::Parse));
        assert_eq!(p.state().done, 0);
        p.event(&progress(Stage::Parse, 7));
        assert_eq!((p.state().done, p.state().total), (7, Some(100)));
    }

    #[test]
    fn connections_then_heights_follow_the_parse() {
        use atlas_index::LinkSummary;
        let mut p = Progress::default();
        p.start();
        p.event(&IndexEvent::StageStarted(Stage::Parse));
        p.event(&progress(Stage::Parse, 100));
        p.pipeline_event(&PipelineEvent::Links(LinkEvent::Started { files: 40 }));
        assert_eq!(p.state().stage, Some(IndexStage::Resolve));
        assert_eq!((p.state().done, p.state().total), (0, None));
        // The read pass shows the stage without a count.
        p.pipeline_event(&PipelineEvent::Links(LinkEvent::Progress {
            pass: LinkPass::Read,
            done: 20,
            total: 40,
        }));
        assert_eq!((p.state().done, p.state().total), (0, None));
        p.pipeline_event(&PipelineEvent::Links(LinkEvent::Progress {
            pass: LinkPass::Resolve,
            done: 30,
            total: 40,
        }));
        assert_eq!((p.state().done, p.state().total), (30, Some(40)));
        // A late parse count does not take the line back.
        p.event(&progress(Stage::Parse, 100));
        assert_eq!(p.state().stage, Some(IndexStage::Resolve));
        p.pipeline_event(&PipelineEvent::Links(LinkEvent::Finished(
            LinkSummary::default(),
        )));
        p.pipeline_event(&PipelineEvent::Measuring);
        assert_eq!(p.state().stage, Some(IndexStage::Measure));
        assert_eq!((p.state().done, p.state().total), (0, None));
        p.pipeline_event(&PipelineEvent::Links(LinkEvent::Started { files: 1 }));
        assert_eq!(p.state().stage, Some(IndexStage::Measure));
    }

    #[test]
    fn progress_is_throttled_and_stage_changes_are_not() {
        let mut p = Progress::default();
        p.start();
        assert!(p.take(0.0).is_some(), "the first state goes at once");
        p.event(&progress(Stage::Walk, 1));
        assert!(p.take(10.0).is_none(), "a count 10 ms later waits");
        assert_eq!(p.deadline(), Some(MIN_GAP_MS));
        let mut sent = 0;
        for i in 0..1000u32 {
            let t = f64::from(i);
            p.event(&progress(Stage::Walk, u64::from(i) + 2));
            sent += usize::from(p.take(t).is_some());
        }
        // 1000 ms of counts: at most 10 a second.
        assert!(sent <= 10, "{sent} updates in a second");
        assert!(sent >= 9, "{sent} updates in a second");
        p.event(&IndexEvent::StageStarted(Stage::Parse));
        let s = p.take(1000.5).expect("a new stage goes at once");
        assert_eq!(s.stage, Some(IndexStage::Parse));
        assert!(p.take(1000.6).is_none());
        assert_eq!(p.deadline(), None);
    }

    #[test]
    fn ready_and_error_publish_at_once() {
        let mut p = Progress::default();
        p.start();
        p.take(0.0);
        p.ready(12, 1);
        let s = p.take(1.0).unwrap();
        assert_eq!(s.phase, IndexPhase::Ready);
        assert_eq!((s.done, s.parse_problems, s.stage), (12, 1, None));
        p.error("disk gone".into(), Some("log".into()));
        let s = p.take(2.0).unwrap();
        assert_eq!(s.phase, IndexPhase::Error);
        assert_eq!(s.error.unwrap().log_path.as_deref(), Some("log"));
    }
}
