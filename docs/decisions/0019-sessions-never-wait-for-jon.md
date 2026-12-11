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

## Addition, 2026-12-11: no permission prompts

Jon reported that the bug session kept asking for his permission. Sessions must never do that.

- Cause found in the session's events: the bug session ran on Haiku, and its `send_message` call to the orchestrator was held with "this connector call requires your approval". Sonnet and Opus sessions made the same call without a prompt. That Haiku is the cause is an inference from this one case.
- Rule: no session runs on Haiku. Work labelled `model:haiku` runs on Sonnet.
- The orchestrator must not depend on a session's message arriving. When a session goes idle, it reads the session's last report from its events and acts on that.
- If a prompt appears in any session again, the orchestrator investigates and removes the cause instead of leaving it for Jon.
