# A bug lane keeps fixes moving beside story work

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Bugs found by the functional tester were queued behind story work and competed for the three implementation slots. Jon asked for a dedicated lane that only picks up issues labelled `type:bug`, works like the merge keeper (monitors and picks work up as it arrives), tells the orchestrator when it opens a pull request, and clears its context between bugs.

## Decision

- There is a **bug lane**: one bug-fix session at a time, in addition to the three story sessions. It only ever works on issues labelled `type:bug`.
- To clear context between bugs (decision 0020), the lane is **a fresh session per bug**, titled `Atlas bug #N: short title`, archived when its pull request is merged. It is not one long-lived session.
- **Pickup.** The orchestrator starts a bug session the moment it files a bug from a test report. An hourly scheduled sweep also looks for `type:bug` issues that are `status:ready` and unassigned, including any filed directly on GitHub, and starts the next one when the lane is free. A bug filed without a full body gets one written first.
- **Order.** Bugs that affect `main` or a gate measurement go first, then oldest first.
- The bug session reproduces first, makes the smallest fix, adds a regression test, opens a pull request, runs the code review and reports STORY COMPLETE to the orchestrator. The merge keeper keeps its pull request current. The orchestrator reviews and merges, as for stories.
- A bug that needs a design change or touches an SDD decision is not a bug-lane job: the orchestrator turns it into a story.
