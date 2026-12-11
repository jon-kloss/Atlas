# Sessions never wait for Jon; the orchestrator answers

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Several sessions run at once and Jon is not watching them. A session that stops to wait for a human stalls its story.

## Decision

- No session other than the orchestrator ever waits for input from Jon, asks him a question, or stops for his approval. Every question, sign-off request and blocker goes to the orchestrator.
- The orchestrator answers with its best effort, using the SDD, the decision records and research. It goes to Jon only when it has no basis for an answer.
- When the orchestrator answers something that Jon would otherwise have settled (a gap or contradiction in the SDD, a scope edge), it picks a working assumption, tells the session to proceed, records it on the issue, and adds it to `docs/plan/QUESTIONS.md` for Jon to confirm later in one sitting.
- Unchanged: the orchestrator still stops for Jon at each milestone gate, when a gate budget fails, and before anything destructive or hard to undo (handoff section 14).
