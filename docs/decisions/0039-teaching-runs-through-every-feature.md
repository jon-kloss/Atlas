# 0039: Teaching runs through every feature, not one guided flow

Date: 2026-12-13. Decided by Jon.

## Context

Outside feedback on the demo said it "looks cooler than it is useful at teaching me". Research spike #354 (`docs/research/teaching-big-picture.md`) proposed a short briefing, a six-stop first tour and a first-open rule, and put six questions to Jon. Reading that summary, Jon added a principle the research had not stated: a single directed flow is not enough.

## Decision

Jon, using the git time-lapse (SDD 14.1, the timeline) as the example: the learning concepts are brought into everything that runs through Atlas.

Every feature teaches on three levels:

1. **Learn that the feature exists and what it is for.** The user can find out about it at the moment it becomes useful.
2. **Learn how to use it.** The feature teaches its own controls at first contact.
3. **Use it to learn about the repository.** The feature is presented as a way to answer a question about this code, and says what it has just shown. For the timeline: not only "drag to scrub", but what the scrub reveals about how this repository grew.

On top of these sits **the repository learning section** (the briefing, the first tour, reading order, learning mode: SDD 11). It takes those features and concepts and combines them to teach the user their repository. It is the place that ties the features together, not the only place where teaching happens.

## Guardrails (added the same day, approved by Jon)

Jon asked that the principle be held to what the research supports, not adopted because it was his idea. Checked against `docs/research/teaching-big-picture.md`:

- **Supported.** Programmers learn large code opportunistically, switching between top-down and bottom-up (von Mayrhauser and Vans, Letovsky), so one directed flow is not enough. Level 1 is progressive disclosure and answers the "too many features at first" complaint about CodeScene. Level 2 is teaching at first contact. Level 3 matches the evidence that people learn code by asking specific questions (Sillito), which is also what the code-city experiments measured. The research had proposed parts of levels 2 and 3 before Jon stated the principle (coach marks at first contact, a reading order from any focus point).
- **Not proven.** No study was found of per-feature teaching in a code tool. That each feature teaches the repository is an extension of the evidence, to be measured with teaching tasks in the test kit (research question 4).

Three guardrails follow from the evidence:

1. **The first-open rule still holds.** A few big pieces first; features introduce themselves one at a time, when reached, never all at once.
2. **Every introduction can be skipped.**
3. **Help fades once used.** Guidance that helps a newcomer slows an experienced user (the expertise reversal effect), so a feature's introduction is shown once and then stays out of the way.

Level 3 is not forced where it does not fit. A feature with no question about the repository to answer (a setting, saving a file) says so in its story and carries no teaching text for it.

## What this does not decide

- The six questions in section 6 of the research document (briefing at the end of M2, the no-AI tour, the first-open rule, teaching tasks in the test kit, coach marks at first contact, the repository's own architecture documents) are still open with Jon. This decision shapes how they are built if approved.
- No milestone order changes here.

## Consequences

- Every interface story from now on states, in its issue, how the feature meets the three levels: how the user discovers it, how it teaches its controls at first contact, and what question about the repository it answers and how it says so. A story that cannot answer the third level says why.
- The principles of the research document (a few big pieces first, one level at a time, detail on demand, teach at first contact and let people skip) apply to each feature's own introduction, not only to the first-open tour.
- The first tour and the briefing are built from the features, so a stop can hand the user to a feature ("see how this district grew" opens the timeline at that district) once that feature exists.
- Features already merged in M1 (lenses and legend, the inspector, the Code tab, the minimap, search) are reviewed against the three levels; gaps become stories in the M2 interface half.
- SDD wording is owed by the orchestrator: a short section in SDD 11 stating the three levels, and a line in SDD 17.6 (coach marks).
