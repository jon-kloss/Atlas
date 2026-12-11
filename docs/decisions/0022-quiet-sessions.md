# Sessions keep their output short

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Nobody reads a sub-session's working output while it runs, and output costs tokens. The merge keeper and the bug-fix session in particular were reporting more than the orchestrator needs.

## Decision

- Sub-sessions do not narrate. No running commentary, no restating of command output, no summaries of what they are about to do.
- **Merge keeper** reports only when a pull request is ready to merge (one line) or when something needs the orchestrator (a source-code conflict, a CI failure it cannot fix mechanically, CI stuck): at most five lines. It says nothing about pull requests that are unchanged, merely behind, or not yet complete. It comments on a pull request only when it resolved a conflict.
- **Bug-fix sessions** message the orchestrator only for a real scope change, when blocked, or with the final STORY COMPLETE of at most six lines.
- **Story and test sessions** follow the same spirit: one line when the plan stands, sign-off requests only for real changes, and reports that carry the facts the orchestrator needs to review and merge (results, numbers, what was not verified) without padding.
- Honesty is not trimmed: what was not verified and any failure are always reported.
