# Session names match their ticket, and every new piece of work gets a clean session

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Jon follows the sessions (lanes) in the Claude app. A lane whose name does not match what it is doing is misleading, and a session that carries context from earlier work into new work makes worse decisions (handoff section 7, step 6).

## Decision

- **Names.** Every session's title names the ticket it is working on, in the form `Atlas #N: short title` for a story and `Atlas test: #N short title` for a test batch. Whenever the orchestrator assigns work, it sets or corrects the title at that moment.
- **Clean contexts.** No session carries context from one piece of work into the next. The orchestrator starts a **fresh session for every story and every test batch**, and archives the session when its work is merged or reported. A session is never handed a second ticket.
- **Functional tester.** This replaces the handoff's single long-lived test session: each batch of merged stories gets its own fresh test session.
- **Merge keeper.** It is a standing role, not a ticket, so it keeps one session named `Atlas merge keeper`. The orchestrator replaces it with a fresh session at each milestone, or sooner if its context grows large.
