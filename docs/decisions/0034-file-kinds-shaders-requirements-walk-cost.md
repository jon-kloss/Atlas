# 0034: Shaders are source, requirements.txt is configuration, the slower walk stands

Date: 2026-12-12. Decided by Jon. Answers question 35.

## What Jon said

"shaders should be source, requirements.txt config, keep the 45%"

## Decision

1. Shader files (GLSL, HLSL, WGSL) are classed as Source and drawn as towers. This changes the SDD 4.1 shape table, which listed shaders under Assets; the table is updated.
2. `requirements.txt` is classed as Configuration. Orchestrator's reading, not Jon's words: this covers pip dependency lists by name (`requirements.txt`, `requirements-*.txt`, `requirements_*.txt`, and `.txt` files directly inside a `requirements/` folder); other `.txt` files stay Documentation.
3. The walk being about 45% slower after #66 (480 to 500 ms against 336 to 344 ms for Linux on a 4-core container, session-measured) is accepted. Line counts stay exact and stay in the walk.

## Follow-up

The table change is made by the session for #67, which owns `classify.rs` and `kinds.rs`. Shaders have no symbol extraction yet, so they are Source with the structure-only flag, like any text language without a grammar; SDD 21 already reads them at 1.0 as non-code formats.
