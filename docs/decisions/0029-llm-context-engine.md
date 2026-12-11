# LLM context: one context engine, as proposed by research #54

Date: 2026-12-11
Decided by: Jon
Status: accepted

## Context

Jon asked for research into the best ways to build, gather and serve codebase context for language models, and a plan for Atlas (issue #54). The result is `docs/research/llm-context.md`. About half its sources were read only as search excerpts (its section 1). Its section 10 put eleven questions to Jon with a recommendation each. Jon, 2026-12-11: "yes to all eleven".

## Decision

Each recommendation in section 10 of the research document is accepted:

1. Local embeddings are built as a measured M4 experiment and ship on only if they pass the gate.
2. A five-tool MCP server and `atlas context` come right after M2 (thin slice C1), not all of MCP in M5.
3. A new crate `atlas-context` (no network, no async, WebAssembly-compatible) is added.
4. Atlas does not generate AGENTS.md-style prose. It offers a deterministic context pack and the MCP command; it writes into the repository only when the user picks `.atlas/`.
5. The 15% index disk budget includes the full-text index.
6. The live evaluation runs on Jon's key, on his machine or a manual CI job; CI runs only the model-free tiers.
7. The MCP server returns code text by default, with secret screening and the deny list; structure-only is a setting.
8. A provider's own citation features are used as an extra signal; Atlas's verifier stays the gate.
9. Bundled SQLite (public domain) is acceptable under the licence rule.
10. A short follow-up session checks the excerpt-only sources with arxiv.org and vendor sites reachable, before the Ask (C3) and embeddings (C4) stories are cut.
11. With a hosted model, paths and symbol names are sent, and settings say so.

## What follows

- The SDD changes listed in section 9 of the research document are approved in principle. The orchestrator applies each to `docs/SDD.md` when the stories of its phase are cut, with the wording checked against the document then; until then the research document and this record stand beside the SDD.
- Phase C0 (keep signature and doc-comment spans; node ids on everything; room for a contentless text index with identifier words) is folded into the M1 parse and store stories now.
- Stories for C1 are written when M2 is planned.
