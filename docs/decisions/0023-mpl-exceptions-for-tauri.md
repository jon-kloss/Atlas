# MPL-2.0 exceptions for five crates Tauri requires (provisional)

Date: 2026-12-11
Decided by: the orchestrator, provisionally. **Needs Jon's confirmation** (`docs/plan/QUESTIONS.md` item 12).
Status: provisional

## Context

AGENTS.md allows permissive licences only and says anything else goes to Jon first. Story #11 found that Tauri 2.13.0 cannot be built without five MPL-2.0 crates, and no feature turns them off:

- Build time only (proc-macro and build script, not linked into the app): `cssparser`, `cssparser-macros`, `dtoa-short`, `selectors`.
- Linked into the app: `option-ext` (through `dirs`).

Jon was away and had told sessions not to wait for him. The SDD chooses Tauri 2, so the SDD already implies these crates. Nothing is distributed during M0.

## Decision

`deny.toml` gets per-crate exceptions allowing MPL-2.0 for exactly these five crates. There is no general allowance for MPL-2.0. The crates are used unmodified and are never vendored or edited.

MPL-2.0 is file-level copyleft: using the crates unmodified as dependencies does not change the licence of Atlas's own code. A distributed build must say where their source can be obtained; that belongs in the third-party notices at M6.

## If Jon says no

Revert the exceptions. Tauri 2 then cannot be used, which reopens the shell choice in the SDD.
