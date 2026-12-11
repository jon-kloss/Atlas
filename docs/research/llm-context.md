# Codebase context for language models: research and a plan for Atlas

Issue #54. Research and design only. Written 11 December 2026.

Nothing here changes the SDD. Section 9 lists every place the plan would change or add to it, and section 10 the questions for Jon. Both need Jon's decision before stories are cut.

---

## Summary

**What the field has learned.**

- No retrieval method wins alone. Measured results point the same way:
  - Plain keyword search (BM25) with identifiers split into words is competitive for code-to-code lookups.
  - Embeddings help most when a person asks in plain language.
  - Combining the two beats either one.
  - A cheap graph built by static analysis (imports, calls) adds a steady few points to finding the right code. Graphs or summaries written by a model cost far more to build and show no clear extra gain.
- Shipping tools converged on an agent loop: the model calls search, read and structure tools step by step, instead of receiving one big retrieved blob.
  - Sourcegraph dropped embeddings for keyword search plus a code graph, for scale and upkeep.
  - Cognition trained small, fast search agents.
  - Claude Code, Codex CLI, Gemini CLI, Cline and Zed use no code index at all.
  - GitHub kept embeddings as one tool among several.
  - Cursor measured grep plus semantic search beating either alone (November 2025). Then, in mid-2026, its staff said it was phasing semantic indexing out in favour of a local regex index. It published no numbers for the change, and I saw this only in excerpts.
  - In 2026 several vendors began selling their context engine as an MCP server any agent can call.
- Long context windows do not remove the need to choose. Every independent benchmark shows quality falling as input grows.
  - Even small test repositories are too big to paste: tokio's source is about 1.6 million tokens. A bare list of django's functions and classes is about 310,000.
- Context files: measured studies (2026) found model-written AGENTS.md files do not help coding agents and add cost. Short, human-written ones help a little.
- The current MCP version (2026-07-28) is stateless and deprecates sampling. The official Rust SDK supports it.
- No defence stops prompt injection completely. Read-only tools with no way to send data out remove the worst case.

**What this means for Atlas.** Atlas already holds what most tools lack: a resolved graph with confidence levels, flows, an error graph, history, owners and a place on the map for every node. The SDD's direction (graph first, full-text search, tools rather than the whole repo, checked citations, no embeddings at first) matches the evidence. The gaps are in the detail:

- citations point at text, not at map nodes;
- no deterministic, model-free description of each node;
- no ranked repository map;
- no rules on the size of tool output;
- the MCP server arrives late (M5) and does not mask secrets;
- no plan for measuring retrieval without a model.

**Recommendation.** Build one context engine, a new `atlas-context` crate, behind three doors: Ask in the app, the MCP server for outside agents, and exports. It serves:

1. **Fact cards**: deterministic descriptions of every node, built from the graph with no model.
2. **A ranked repository map**: shaped like the city's own zoom levels, and byte-stable so model providers can cache it.
3. **Search**: full-text over split identifiers and comments, with exact regex checks.
4. **Graph tools**: neighbours, flows, blast radius, risks, history.
5. **Reads**: line ranges, always anchored to node ids.

Every result carries node ids, so every answer is also a picture on the map.

- **Embeddings:** optional, local and off by default, measured on the test set in M4. They ship on only if they measurably improve retrieval.
- **First thin slice:** a five-tool MCP server and `atlas context` command on ripgrep and tokio, with a model-free retrieval test in CI. It fits after M2.

**What the user sees.**

- Asking a question frames the cited code on the map.
- While the answer is written, buildings pulse as the model reads them.
- Every sentence links to a line. The answer is drawn on the map in layers: cited code, code that was read, and code that was searched.
- When nothing is found, the answer says so and the map shades the areas that were searched.
- Outside agents (Claude Code and others) get the same tools over MCP, and the user watches them move through the city.

**Changes to the SDD (section 9):**

- the AI retrieval row in section 2;
- 12.2 to 12.7, the AI chapter;
- 16.1, the MCP tools;
- 18.1, 18.4 and 18.7: the new crate, new tables and new commands;
- 19 and 20, budgets and privacy;
- 23.1: the MCP slice moves earlier and the M4 gate gains detail.

**What I am unsure of.**

- This session's network blocked arxiv.org, huggingface.co and most vendor blogs. About half the sources were read only as search-engine excerpts, and they are marked as such. Numbers from those excerpts should be checked against the papers before a decision rests on one of them.
- No study measures how retrieval quality falls as repository size grows.
- No independent study shows that a code-intelligence MCP server improves agent results. Atlas must measure this, not claim it.
- The full-text index on `linux` may break the 15% disk budget. I measured the index alone at 2.8% to 18.7% of source size, depending on settings.

---

## Contents

1. Scope, method and how far to trust the sources
2. What Atlas gathers today, and what the SDD plans
3. State of the art
4. Atlas judged against the evidence
5. Proposed design
6. Quality: how answers are measured
7. Privacy and security
8. Implementation plan
9. Every change to the SDD
10. Open questions for Jon
11. Measurements made for this document
12. Sources

---

## 1. Scope, method and how far to trust the sources

The work covered:

- the repository (`AGENTS.md`, the SDD, every decision record, the code in `crates/`);
- five parallel research passes, one per area: tools part 1, tools part 2, retrieval, the model side and MCP, and structure, grounding and evaluation;
- measurements on the pinned `linux`, `django` and `tokio` commits (section 11).

**Reachability.** This session's network refused or could not resolve these hosts:

- papers and models: arxiv.org, huggingface.co, semanticscholar.org;
- vendors: openai.com, sourcegraph.com, github.blog, docs.github.com, cognition.ai, augmentcode.com, greptile.com, modelcontextprotocol.io, trychroma.com, simonwillison.net, jetbrains.com;
- web.archive.org.

These hosts worked: github.com, raw.githubusercontent.com, crates.io, anthropic.com, claude.com, platform.claude.com and code.claude.com.

**How sources are tagged:**

- **[opened]**: read at the primary source.
- **[excerpt]**: seen only through search-engine excerpts of the primary page. Treat the numbers as reported by the author, relayed by excerpt, and not checked on the page.
- **[vendor]**: measured by the company selling the product, on its own test set.
- **[measured]**: a number from a stated benchmark by a non-vendor author. I did not reproduce it.

**Spot checks I made myself, on primary sources:**

- the MCP 2026-07-28 changelog (stateless protocol; sampling, roots and logging deprecated);
- the current `rmcp` version on crates.io.

Before stories are cut from section 8, the [excerpt] numbers that decisions rest on should be checked against the papers. That needs arxiv.org allowed in the environment, or a session that can reach it (open question Q10). The decisions that rest most on excerpts are the embeddings gate (section 5.7) and the eval design (section 6).

---

## 2. What Atlas gathers today, and what the SDD plans

### 2.1 Built today (main at `07364c6`)

| Crate | What it gathers that matters for context |
| --- | --- |
| `atlas-walk` | File list honouring `.gitignore`, language by extension, BLAKE3 content hash, a size limit for parsing (2 MB), skipped vendored folders. No kind-of-file classification, no `atlas.toml`, no watching, no git |
| `atlas-parse` | Parallel tree-sitter parse for C, Rust, Python, JavaScript and TypeScript. One query per language that captures definition **names** only (`@name`). It counts error nodes. It keeps no positions, signatures, doc comments, references, calls or imports |
| `atlas-bench` index suite | Walk, hash, parse and symbol query on the pinned `linux` commit |
| `atlas-core` | Almost empty |

There is no graph store, no SQLite, no resolver, no adapters, no git reader and no AI or MCP crate yet.

**Measured on the M1 Mac** (`docs/reports/m0/m1-mac-index-cold.json`):

- `linux`, 96,063 files, 1.64 GB: walk, hash, parse and query took 27.9 s cold, 62% of the 45 s budget for the whole pipeline.
- 950,315 definitions were found: 932,867 in C, 10,143 in Rust and 7,305 in Python.
- **About half the C files (32,581 of 64,473) contain tree-sitter error nodes.** This is mostly macro-heavy kernel code. For context, it means names and spans in those files are partly guesses, and any tool output must carry the parse-problem flag the SDD already shows on the map (SDD 17.3).

So everything an LLM would need, beyond file names and definition names, is still to be built. The context work can shape the index before it hardens: positions, signatures, doc spans, reference sites and the text index.

### 2.2 Planned by the SDD

- **Graph (5, 6, 18.4):** nodes for units, modules, files, symbols, entry points, externals and resources. Edges with a kind, a confidence and a count, plus edge sites (file and line). Metrics, risk markers, history, plots, summaries, notes and an FTS5 table `text_index(path, body)`.
- **Flows and the error graph (7, 8):** derived, recorded and authored flows; error sources, carriers, sinks and dead ends; risk markers; edge cases per function.
- **Learning (11):** briefing, tours, reading order, three depths, glossary, notes, "why is this here".
- **AI (12):**
  - seven features;
  - a grounding contract: tools not the whole repo, a citation on every factual sentence, citations checked, "not found" with what was searched, buildings pulse as the model reads, inference labelled;
  - retrieval: graph first, then FTS5, cached summaries as a table of contents, no embeddings in 1.0;
  - summaries cached by content hash;
  - three providers, cost controls and fixed limits.
- **Agents (16):** `atlas mcp` with eight read-only tools; agent watching through hooks.
- **Privacy (20):** nothing leaves the machine unless the user turns AI on; secrets screened; repository text is untrusted.

---

## 3. State of the art

### 3.1 How shipping tools build and serve code context

| Tool | Index | Retrieval at question time | Public lesson |
| --- | --- | --- | --- |
| Claude Code (Anthropic) | None precomputed. `CLAUDE.md` files are loaded up front. Optional language-server plugins (2026) | Agentic: glob, grep and read tools in a loop; sub-agents return short summaries; compaction keeps recent files | Anthropic recommends "just in time" retrieval with lightweight identifiers (paths, queries) over pre-loading [opened, 2025-09-29]. See also 3.1.1 |
| Cursor | Until 2026: Merkle-tree sync of file hashes; chunks embedded; vectors stored remotely. From 2026: a local sparse n-gram regex index ("Instant Grep") | Agent with grep (and, until 2026, semantic search) | Semantic search gave +12.5% average accuracy on an internal "Context Bench" and +0.3% code retention in an A/B test. Grep plus embeddings beat either alone [vendor, excerpt, 2025-11-06]. Regex from 16.8 s to 13 ms on a monorepo [vendor claim, excerpt, 2026-03-23]. Semantic indexing phased out mid-2026, with no numbers published [staff forum posts, excerpt] |
| Aider | Tree-sitter `tags.scm` definitions and references per file, cached by modification time | A **repository map**: a file graph ranked by personalised PageRank, weighted towards identifiers mentioned in the chat, then cut to a token budget by binary search | No published precision numbers. It is a heuristic that works well in practice [opened: `repomap.py`] |
| Sourcegraph Cody / Amp | Cody: keyword search (adapted BM25) plus a code graph over Sourcegraph's search index. Embeddings were removed in about 2024 | Cody: retrieval then ranking. Amp: sub-agents (search, "Oracle", "Librarian") | Embeddings were dropped for a system that scales to many large repositories and needs little upkeep. Search-based context "works as well as embeddings" [claim, excerpt]. Retrieval recall from MCP rose 0.120 to 0.272 while task reward did not move [vendor, excerpt] |
| GitHub Copilot | Remote semantic index for GitHub-hosted repositories; "external ingest" uploads other workspaces | Semantic search when the agent needs it; text search until the index is ready | New embedding model (September 2025): +37.6% retrieval quality, about 8x smaller index in memory [vendor, excerpt]. Reads `copilot-instructions.md`, `AGENTS.md` and, since 2026, `CLAUDE.md` |
| Windsurf / Cognition (Devin Desktop since June 2026) | Earlier: embeddings plus "Riptide" retrieval | SWE-grep: small models trained with reinforcement learning, up to 8 parallel grep, glob and read calls per turn, at most 4 turns | Matches frontier models at finding code "an order of magnitude" faster [vendor, excerpt, 2025-10-16]. Argues embedding retrieval can be "counterproductive" |
| Augment | Per-user real-time embedding index; quantised vectors for 100M-line codebases | Context Engine, also sold over MCP since February 2026 | Their SWE-bench agent did well with grep and find; embeddings become essential at large scale (talk, September 2025) [excerpt]. +70–80% quality on 300 Elasticsearch pull requests with their MCP [vendor, excerpt, one repository] |
| Greptile | Code graph plus embeddings of plain-language summaries of code | Since v3 (November 2025): an agentic review loop | Query-to-code similarity 0.728 against query-to-description 0.815: embed descriptions, not raw code [vendor, small experiment, excerpt] |
| JetBrains Context (2026) | Organisation-wide incremental embedding index | MCP and command line; returns locations, not code | Up to 68% fewer agent runs and 48% lower cost on 205 SWE-bench tasks plus internal tasks [vendor, excerpt] |
| Qodo | Context engine; Qodo-Embed models | Agentic deep-research | DeepCodeBench: 1,144 pull-request-mined questions. Fact recall: Qodo about 76–80%, Codex 74%, Claude Code 64% [vendor, excerpt] |
| DeepWiki / Codemaps (Cognition) | Generated wiki pages per repository, hosted | MCP tools: `read_wiki_structure`, `read_wiki_contents`, `ask_question` | No public description of how pages are generated [excerpt] |

**What the table says:**

- Every serious tool ends in an agent loop over search and read tools.
- The argument is about which tools that loop gets: grep only, grep plus embeddings, or grep plus a graph.
- The vendors that measured on their own data found a hybrid best (Cursor in 2025, GitHub). The vendors that dropped embeddings did so for scale and operating cost, not quality (Sourcegraph). Others replaced them with faster agents (Cognition), or with a fast grep index as models improved (Cursor in 2026, unmeasured in public).
- Sourcegraph's result is a warning for Atlas: better retrieval recall did not by itself raise task success.

### 3.1.1 Claude Code, Cursor, Aider, Cline, Continue, Zed, Codex and Gemini CLI

These tools were read in their own repositories where possible: Aider, Codex, Gemini CLI, Continue, Zed, Cline [opened]. Cursor and Cline's blogs were read through excerpts only.

- **Claude Code** [opened, code.claude.com docs]:
  - No code index.
  - At launch it loads `CLAUDE.md` (and `CLAUDE.local.md`) from the working folder and its parents. Folder-level files load when a file there is touched. Rules in `.claude/rules/` can be scoped to paths. `AGENTS.md` can be used instead.
  - The docs advise keeping each file under 200 lines.
  - Auto-compaction near the limit. Tool definitions load only when needed.
  - Optional 2026 plugins add a read-only language-server tool (definitions, references, diagnostics). They need the language server on the user's path, which means running project tooling.
  - Its creator is widely quoted as saying early versions used a local vector database and "agentic search generally works better" [excerpt]. No eval is published.
- **Cursor:**
  - See the table above.
  - Index reuse across teammates' clones by simhash over the Merkle tree: p99 time to index from 4.03 h to 21 s [vendor, excerpt, 2026-01-27].
  - The 2026 reversal to "Instant Grep" is reported only in staff forum replies [excerpt]. It is the most recent signal in the field, and it is not backed by published numbers.
- **Aider** [opened: `repomap.py`, docs, 2023 blog]:
  - Tags from tree-sitter queries give definitions and references per file, cached by modification time in a SQLite cache.
  - The file graph has edges from referencing file to defining file. Each edge is weighted by the square root of the reference count, then by multipliers:
    - ×10 for identifiers mentioned in the chat;
    - ×10 for long, descriptive names;
    - ×0.1 for private names;
    - ×0.1 for names defined in many files;
    - ×50 for files in the chat.
  - Personalised PageRank ranks the files, and each file's rank is split across its definitions.
  - The default budget is 1,024 tokens, larger when no files are in the chat. A binary search fits the budget to within 15%.
  - Output is a per-file outline of definition lines with elision markers.
  - No published eval.
- **Cline:**
  - Its blog argues against indexing: chunks break code, indexes go stale, and embeddings are a second copy of the code [excerpt].
  - Its current tools are read, search (ripgrep), commands, patching and web fetch, with no index [opened].
- **Continue:**
  - The old `@Codebase` combined local embeddings (all-MiniLM-L6-v2 through transformers.js) with keyword search. It retrieved 25 results and kept the top 5.
  - Its docs now mark this "deprecated" and point to agent mode with search tools, rules files and MCP [opened]. No reason is published.
- **Zed:**
  - Removed its semantic index in 2024 to "redesign it from scratch" [excerpt], and has none today [opened].
  - The agent has grep, find path, read, list, language-server diagnostics, terminal, sub-agents and web search.
  - It reads `AGENTS.md`, `.rules` and `CLAUDE.md`.
- **Codex CLI** [opened: source]:
  - Shell, patch and web search. The system prompt tells the model to use `rg`.
  - `AGENTS.md` files are concatenated from the project root down to the working folder, under a byte budget. Nothing is loaded for untrusted projects.
- **Gemini CLI** [opened: docs]:
  - Glob, grep, read and shell, plus a built-in "codebase investigator" sub-agent.
  - `GEMINI.md` files are loaded hierarchically and just in time.

**Pattern:**
- Every one of these now relies on agentic search plus instruction files.
- Continue, Zed and (by staff report) Cursor removed or deprecated embedding indexes. Claude Code dropped one before launch.
- Aider's ranked tree-sitter map is the one structural, model-free index still shipping in this group.
- None of the claims that "agentic grep is enough" comes with a published eval. The only published numbers, Cursor's in 2025, favoured adding semantic search.

### 3.2 Structural context

- **SCIP** [opened]: the spec moved to the `scip-code` organisation on GitHub (Apache-2.0). The Rust crate `scip` is at 0.10.0 (2026-09-03), with frequent minor versions. LSIF is legacy: Sourcegraph stopped reading it in 4.6.
- **Most SCIP indexers run project tooling** [opened, READMEs and source]. This collides with SDD rule "never executed":
  - scip-java runs the Gradle or Maven build.
  - `rust-analyzer scip` loads build-script output and proc macros by default.
  - scip-clang wants a build for generated headers.
  - scip-typescript wants `npm install` first.
  - scip-python calls `pip`.

  Atlas can import an index the user made (SDD 18.3 already says "if an index file is present"). It must never run an indexer itself.
- **GitHub stack-graphs** was archived on 2025-09-09 and is unsupported [opened]. `tree-sitter-graph` is dormant (last release December 2024). Neither is a base for Atlas's resolver.
- **`tree-sitter-tags`** 0.27.2 moves in lockstep with `tree-sitter` 0.27.2 [opened], the version `atlas-parse` already uses. Tags queries are the cheapest source of definition and reference sites, and the base of Aider's map.
- **Glean** (Meta, BSD) and **Kythe** (Google) store typed facts and cross-references, but both are build-driven. Joern's code property graph (Apache-2.0) suits security analysis. CodeQL's licence forbids private-code use without a paid GitHub licence [excerpt], so it is not usable.
- **Resolution without a compiler** [excerpt]:
  - PyCG: about 99% precision and 70% recall on Python call graphs.
  - JavaScript studies: high precision, recall falling on dynamic features.
  - No study measures plain name matching against type-aware resolution across languages. Atlas's own SCIP comparison (SDD 18.3) will be the measurement.

### 3.3 Retrieval: what is measured

**Lexical retrieval:**
- SWE-bench's original BM25 baseline missed every relevant file in almost half the tasks at a 27K-token budget [excerpt, arXiv 2310.06770].
- "Practical Code RAG at Scale" [excerpt, arXiv 2510.20609, Oct 2025]:
  - BM25 with word-level identifier splitting was "the most effective and practical" for code-to-code completion, an order of magnitude faster than dense retrieval.
  - For plain-language-to-code tasks (bug localisation), dense encoders consistently won, at about 100x the latency.
- "Embeddings vs. Grep" [excerpt, arXiv 2611.20455, Nov 2026]:
  - Much of the dense advantage on code benchmarks is an artefact of the setup: BM25 run over chunks instead of whole files, and queries missing the code's own identifiers.
  - With whole-file BM25 and identifier expansion, BM25 matches dense retrieval.
  - Fusing the two scored nDCG@10 0.609, against 0.550 for dense alone and 0.507 for BM25 alone.
- Zoekt-style trigram indexes take about 3x the corpus on disk [excerpt]. My SQLite trigram measurement agrees (1.86x for the index alone, section 11).

**Embeddings:**
- Code-specific models are now small enough for a laptop, and some are permissively licensed (table in 5.7).
- The CoIR benchmark's numbers differ between its own leaderboard and MTEB's copy, so cross-model comparisons are loose [opened: CoIR README].
- Embeddings "degrade sharply" on issue-to-code localisation compared with classic code search, and recover with fine-tuning [excerpt, CORE-Bench, arXiv 2606.11864].
- A call-graph-aware dense retriever added at least 15 points of recall at repository level [excerpt, CoRet, arXiv 2505.24715].

**Chunking:**
- AST-based chunking (cAST) gives +4.3 Recall@5 over fixed line chunks [excerpt, arXiv 2506.15655].
- An independent study of 864 settings found cAST and a sliding window comparable, function-only chunks worst, and context length mattering more than chunk shape [excerpt, arXiv 2605.04763].

**Rerankers:**
- On code, a small reranker made results worse: Qwen3-Reranker-0.6B scored 73.42, below the 75.41 of its own embedding first stage. The 4B and 8B rerankers gained about 6 points [opened: Qwen3-Embedding README].

**Graph-based retrieval:**
- Static graphs from AST, imports and calls give consistent single-digit-point gains in localisation [excerpt]:
  - RepoGraph +2.3 points resolved on SWE-bench Lite;
  - LocAgent 92.7% file-level accuracy;
  - OrcaLoca 83% file match;
  - LARGER +12–14 file Acc@5 from graph expansion inside a grep-style agent.
- Graphs built by a model cost about 70x more to index in one small test, with no clear gain [excerpt, arXiv 2601.08773].
- I found no measured evaluation of Microsoft GraphRAG on code.

**Hierarchical summaries:**
- RAPTOR's large gain is on prose.
- On code, results come from one team each:
  - Code-Craft: up to +27 points top-1 on one codebase [excerpt].
  - RepoUnderstander: +18.5% relative [excerpt].
- The evidence is thin, and the cost grows with repository size.

**Agentic search against a precomputed index:**
- "Deep Agentic Search" on repository question answering (SWE-QA): a semantic index scored 65.2% against 46.2% for a grep sub-agent, at under half the cost per correct answer. 42% of agent failures happened at the hand-off between planner and sub-agent [excerpt, arXiv 2608.01507].
- ContextBench (1,136 tasks): agents over-retrieve, and often look at the right code without using it [excerpt, arXiv 2602.05892].
- CodeRAG-Bench: retrieval gains on repository-level tasks are "rather limited" [excerpt].
- The evidence is mixed. Question answering leans towards a precomputed index; localisation leans towards agents that have structure tools.

**Repository size:**
- I found **no study** of retrieval recall against the number of files. This is the largest gap.
- Engineering evidence: trigram indexes scale to all of GitHub (Blackbird: 25 TB index) [excerpt].
- BM25 precision collapses as k grows: 3.4% at top-30 [excerpt, arXiv 2601.13713].

### 3.4 The model side

**Long context** (measured):
- Accuracy dips for text in the middle of the input ("Lost in the Middle").
- Only about half of the models tested handle their claimed 32K length (RULER) [opened].
- When the needle shares little wording with the question, 10 of 12 models fall below half their short-context score at 32K (NoLiMa) [opened].
- Near-miss distractors hurt more than noise (Chroma, "Context Rot", 2025) [excerpt].
- The best vendor number for 2026 is 76% on an 8-needle retrieval at 1M tokens (Claude Opus 4.6, February 2026) [vendor, opened]. That is still a quarter of needles missed.
- Code is full of near-miss distractors (similar names, overloads, copies), so pasting the repository is the wrong default even where it fits.

**Prompt caching** [opened for Anthropic and the OpenAI cookbook; excerpt for Google]:
- All three providers cache an exact prompt prefix.
- Anthropic: up to 4 breakpoints, 5-minute or 1-hour lifetime, cache reads at 0.1x the input price or less on current models.
- OpenAI: automatic from 1,024 tokens, 50–90% discount.
- Gemini: implicit and explicit caches.

Consequence: a repository map placed first must be **byte-stable**: deterministic order, versioned, and not regenerated every turn. Compaction and editing earlier turns break the cache.

**Context management:**
- Anthropic reports +39% on an internal agentic-search eval from context editing plus a memory tool, and 84% fewer tokens over 100 turns [vendor, opened].
- Its API now offers server-side compaction, because "response quality degrades as a conversation grows" [opened].

**Tool design** [opened]:
- Anthropic's guidance (September 2025):
  - consolidate tools around tasks;
  - use namespaced names;
  - return meaningful names, not opaque ids;
  - offer a concise or detailed response format;
  - paginate, filter and truncate with steering text;
  - give actionable error messages.
- Claude Code caps tool responses at 25,000 tokens by default and warns above 10,000. It saves results over 50,000 characters to disk.
- SWE-agent found search output listing only matching files works better than full context per match, and that a 100-line file window works best. Its search tools return at most 50 results [opened docs; ablation numbers not verified].

### 3.5 MCP and context files

**MCP specification 2026-07-28** [opened: spec repository and changelog]:
- **Stateless:** the `initialize` handshake and sessions are gone. Version and capabilities travel with each request.
- **Deprecated:** sampling, roots and logging. Servers are told to call model APIs directly rather than ask the client to sample. Elicitation and sampling requests now use "multi round-trip requests".
- **Tools:** may declare an `outputSchema` and return `structuredContent`. They may return `resource_link` items the client can fetch later. Annotations include `readOnlyHint`. `tools/list` should be in a deterministic order "aiding caching". Results can carry a cache TTL.
- **Unchanged:** cursor pagination, progress, cancellation, resources, prompts and completion.
- Clients must treat annotations as untrusted unless they trust the server.

**Official Rust SDK:** `rmcp` 3.13.0 (2026-12-09), Apache-2.0, released every one to two weeks, implements 2026-07-28 [opened: crates.io].

**Existing code MCP servers** [opened unless marked]:

| Server | Backing index | Licence |
| --- | --- | --- |
| Serena | Language servers | GPL-3.0: ideas only |
| GitHub MCP server | GitHub API | MIT |
| CodeGraphContext | Tree-sitter graph, optional SCIP | MIT |
| code-graph-rag | Tree-sitter, SQLite or a graph database | MIT |
| mcp-language-server | Any language server | BSD-3 |
| Sourcegraph, Augment, DeepWiki, JetBrains | Hosted or IDE indexes [excerpt] | Commercial or hosted |

- **I found no independent, controlled measurement that any of these improves agent results.** The only numbers are vendor numbers.
- Language-server-based servers run project tooling, which Atlas never does.

**Context files** [excerpt unless marked]:
- AGENTS.md is now a Linux Foundation (Agentic AI Foundation) project [opened: agents.md repository, MIT].
- The ETH Zurich study "Evaluating AGENTS.md" (arXiv 2602.11988, February 2026) found:
  - context files lowered task success against no file, and raised cost by more than 20%;
  - model-generated files had a small negative effect;
  - developer-written ones gave about +2–4 points, not significant in one version of the abstract.

  The authors advise omitting generated files and keeping human ones to minimal requirements.
- Other studies:
  - A study of Codex on 124 pull requests found AGENTS.md cut runtime 29% and output tokens 17% at the same success (arXiv 2601.20404).
  - An ACL 2026 workshop ablation found no measurable change in correctness (arXiv 2607.27250).
- llms.txt: about 28% of 137,000 domains publish one, but 97% of those files received no requests in a month (Ahrefs, May 2026).

**Lesson for Atlas:** do not generate prose context files. A small factual pointer ("this repository has an Atlas index; here is the MCP command") and live tools are better supported by the evidence than a generated essay.

### 3.6 Grounding and verification

- **Anthropic Citations API** [opened]: guarantees valid pointers into documents the caller supplies, but not that every claim is cited. Supplied documents can be plain text, PDF, custom content, or `search_result` blocks in tool results. It cannot be combined with structured output.

  A custom-content document with one block per source line would make citation indices equal line numbers. That is my inference; I have not tested it.

  Only one of Atlas's three provider families has this, so Atlas must verify citations itself, as SDD 12.2 already says.
- **Hallucinated names** are common [excerpt]:
  - 5.2% (commercial models) to 21.7% (open models) of generated package names do not exist ("We Have a Package for You!", USENIX Security 2025).
  - Valid calls to rarely used APIs only 38.6% of the time on CloudAPIBench.
  - Checking names against an index measurably helps: De-Hallucinator retrieves the project's real APIs from the model's draft, and CloudAPIBench showed index-gated retrieval adds 8 points.
- **Citation quality** is evaluated for prose with ALCE-style citation precision and recall. On code there is one small study (180 queries, one author) [excerpt, arXiv 2512.12117].

### 3.7 Evaluation

**SWE-bench is not a usable yardstick for Atlas:**
- OpenAI stopped reporting SWE-bench Verified as contaminated and flawed (February 2026).
- It then withdrew its recommendation of SWE-bench Pro (about July 2026).
- Epoch AI rates both as flawed [excerpt].
- Both measure patching, not understanding.

**Repository question answering** [excerpt]:
- SWE-QA (576–720 questions, Python, judged by a model).
- SWE-QA-Pro (260 questions, filtered so a model cannot answer without the repository).
- DeepCodeBench (1,144 questions mined from pull requests, scored on fact recall).
- CodeAssistBench (3,286 questions from issues).
- RepoQA (500 "find the function" tasks, deterministic).
- ContextBench (gold locations at file, block and line level).

**Model-as-judge:**
- Rubrics and fact lists agree with humans better than holistic grades.
- The human ceiling is low: Fleiss κ 0.31 on patch validity.

**How product teams build test sets:**
- They mine questions from pull requests and issues.
- They label gold facts and gold locations.
- They score location recall@k without a model, and fact recall with a judge.
- They confirm with online metrics (Cursor, Sourcegraph, Qodo, Augment) [excerpt].

### 3.8 What can run on a laptop

- **Permissive embedding models small enough for a laptop CPU:**
  - CodeRankEmbed (137M parameters, MIT);
  - Snowflake Arctic Embed (22M–568M, Apache-2.0) [opened];
  - Qwen3-Embedding-0.6B (Apache-2.0 per its model card, still to be confirmed).
- **Not permissive:** EmbeddingGemma (Gemma terms), jina-code-embeddings (CC-BY-NC), SFR-Embedding-Code (CC-BY-NC), Qodo-Embed (OpenRAIL or custom).
- **No published CPU throughput** for any of them. It has to be measured on Jon's machines.
- Local chat models are already covered by SDD 12.5 through the OpenAI-compatible endpoint.

### 3.9 Prompt injection

- Repository text is untrusted. Tool poisoning and malicious issues have hijacked agents through MCP [excerpt].
- Willison's "lethal trifecta": private data, untrusted content and a way to send data out, in one agent [excerpt].
- Measured defences reduce attacks but none removes them [excerpt]:
  - Spotlighting (marking or encoding untrusted text) cut attack success from over 50% to under 2% on GPT models. The authors warn that data marking may not suit code.
  - CaMeL's privileged and quarantined split solved 77% of tasks with provable security, against 84% undefended.
- For Atlas, the structural defence matters most: tools that cannot write or reach the network, and a user interface that never fetches a URL a model wrote.

---

## 4. Atlas judged against the evidence

| SDD part | Verdict | Evidence and reasoning |
| --- | --- | --- |
| 1 "Every claim links to code" | **Strong** | Matches the direction of every serious tool. Most tools show references; few verify them |
| 2 / 12.3 "AI retrieval: graph plus full-text search, no vector database in 1.0" | **Strong as a default, should change in wording** | Lexical plus a static graph is well supported (3.3). But the evidence that embeddings help plain-language questions is the strongest single finding for Ask's main use: Cursor's A/B test, "Deep Agentic Search" 65% against 46%, dense beating sparse on bug localisation. "Added only if answers prove weak" leaves the experiment undesigned. Change it to a measured gate in M4 (5.7) |
| 12.2 grounding contract | **Strong, with three gaps** | (a) Citations are `path:start-end` text only: they should carry a node id and content hash, so the map can show them and they can go stale visibly. (b) A relational claim ("A calls B") can be checked against the graph, not just against the quoted lines. (c) No rule on how tool output is fenced against injection |
| 12.2.1 "tools, not the whole repo" | **Strong** | Long-context evidence (3.4) and Anthropic's own guidance. Even tokio is about 1.6M tokens |
| 12.2.5 buildings pulse as the model reads | **Strong and rare** | Nothing else surveyed shows retrieval on a spatial map. This is Atlas's edge, and the design makes it exact (5.6) |
| 12.3 "full-text search (SQLite FTS5)" | **Weak as written** | `text_index(path, body)` with the default tokenizer splits `snake_case` but not `camelCase`, stores a second copy of every file, and is file-grained. Measured on `linux`: 1.33x the text with content stored. Contentless with identifier splitting and per-symbol rows is the fix (5.3). Trigram is ruled out: 2.34 GB on `linux` |
| 12.3 "cached summaries act as a table of contents" | **Keep, but demote** | Evidence for model-written hierarchical summaries on code is thin (3.3), and they can be wrong. They should never count as evidence for a citation. A deterministic fact card should come first, with the summary as a lazy extra |
| 12.4 summaries on first view, by content hash | **Strong**, missing key fields | The cache key also needs the model and prompt version. Module summaries should be keyed on their children's hashes. "Summarise everything" on `linux` is about 315M input tokens (estimate, 5.2): the cost screen must say so |
| 12.5 providers | **Strong** | Native citation features differ per provider, so Atlas's own verifier stays the gate |
| 12.6 data controls | **Gap** | Screening applies to "AI requests" only. The MCP server and exports hand code to outside agents and are not covered. The answer view must never load a remote URL from model output, an exfiltration path |
| 12.7 limits | **Mostly strong** | 12 tool calls and 60,000 input tokens are reasonable. Missing: a per-tool output cap, pagination, and a byte-stable cached prefix |
| 16.1 MCP tools | **Good set, weak contract** | Missing tools: text search, read a line range, repository map, address lookup. Missing rules: size caps, pagination, structured output, resource links, `readOnlyHint`, deterministic order, secret masking, deny list, injection fencing. "An agent that asks the graph first reads less code and misses fewer callers" is unmeasured. No independent evidence exists for any code MCP server, so it must be measured |
| 16.1 timing (M5) | **Should change** | MCP is the cheapest way to prove the context engine with real agents, needs no model key in Atlas, and the protocol is now stable (2026-07-28). It can come right after M2 |
| 16.2 watching agents | **Strong** | Unique. The MCP tool calls already give exact read sets |
| 18.3 SCIP import | **Strong, with a caution** | Most indexers run project tooling, so Atlas must only import. The docs should say how users make an index safely |
| 18.4 data model | **Missing fields** | No signature, doc comment or span columns. No answer log. FTS layout as above |
| 20 privacy | **Strong**, gaps as in 12.6 | MCP row needs secret masking and the deny list |
| 23.1 M4 gate "100 fixed questions, 85% cited and correct" | **Strong**, underspecified | Needs a question mix, gold locations, a judging method, unanswerable questions, and a part that runs without a model (section 6) |
| Exports (15.3) and context files | **Missing** | No exported context for outside agents. Evidence says do not write prose files. Export a factual pack and the MCP command (5.5) |

---

## 5. Proposed design

### 5.1 Principles

1. **One engine, three doors.** Ask, MCP and exports call the same functions and the same ranking. A question answered in the app and the same question asked by Claude Code over MCP see the same evidence.
2. **Deterministic first.** Everything the engine returns is computed from the index without a model, except summaries. Model-written text is labelled and never used as evidence.
3. **Node-anchored.** Every item the engine returns carries a node id and a line range with the content hash it was read at. That is what makes "always the correct visual representation" possible: the map draws ids, not text.
4. **Small, ranked, paginated.** Every tool has an output cap, a stable ranking and a cursor. Nothing returns "everything".
5. **Untrusted by construction.** Repository text is always returned as fenced data with provenance, never as instructions. No tool writes, executes or reaches the network.
6. **Measured, not claimed.** Every retrieval choice is gated by the test set in section 6.

### 5.2 What is gathered, and what it costs

Basis for the estimates:
- the pinned `linux` commit: 96,063 files, 1.64 GB, 950,315 definitions found by M0;
- the M1 Mac cold index of 27.9 s;
- my measurements in section 11.

Every number below marked *estimate* is not measured.

**At index time** (stages 3 to 7 of SDD 18.2), beyond what the map needs:

| What | Per | Why | Extra index time on `linux` | Extra disk on `linux` |
| --- | --- | --- | --- | --- |
| Definition span (start and end byte and line) | Symbol | Read exactly a symbol; anchor citations | About 0: same query, keep positions | About 16 bytes x 950k = 15 MB (*estimate*) |
| Signature span and doc-comment span | Symbol | Fact cards, search, hover | Small: one more capture per query (*estimate*: under 10% of parse time) | Spans only, about 16 bytes each, 15 MB. Text is read from the file when served, never stored |
| Reference sites (name, line, enclosing symbol) | Reference | Resolver input (already planned) and `references` tool | Already planned for M2 | Already planned (`edge_site`) |
| Identifier words (split on case, `_`, digits) | Symbol and file | Search that matches `parseJson` to "parse json" | Done while filling the text index | Inside the text index |
| Text index rows: identifiers, comments and strings per symbol body, plus a per-file remainder | Symbol and file | Ranked full-text search with symbol-level hits | Measured: 13–18 s single-threaded in Python for the whole tree; Rust batched in parallel should be lower (*estimate*) | Measured, contentless: 45 MB with `detail=none`, 307 MB with `detail=full`. `detail=column` about 95 MB (*estimate* from the measured difference) |
| Entry points, resources, flows, error graph, risk markers | As SDD | Already planned | Already planned | Already planned |
| Repository-map ranks: personalised PageRank over the file graph, plus reach | File, module | The ranked map (5.4) | Under 1 s for about 100k files and about 1M edges (*estimate*) | One float per node: under 2 MB |
| Glossary terms (SDD 11.5) | Repository | Query expansion: project words to identifiers | Already planned | Small |
| Commit messages and authorship per file | Commit | `history` tool, "why is this here" | Already planned (stage 6) | Already planned. Messages are read from git on demand, not copied |

**Derived lazily** (never at index time):

| What | When | Cost |
| --- | --- | --- |
| Fact cards (5.3) | On request, from tables plus spans | Under 5 ms each (*estimate*). Nothing stored |
| Summaries (SDD 12.4) | On first view, or "summarise everything" with a confirmed estimate | Model tokens. Whole `linux` is about 1.26 GB of text / 4 bytes per token, about **315M input tokens** (*estimate*). Django: about 9.5M |
| Embeddings, if enabled (5.7) | Background, district by district, after indexing | Not measured. Must be measured before the gate decision |

**Budget check against SDD 19** ("index on disk under 15% of source size", 246 MB for `linux`):

- The text index alone ranges from 45 MB (`detail=none`, 2.8%) to 307 MB (`detail=full`, 18.7%).
- `detail=column` (*estimate* 95 MB, 5.8%) keeps column filters and BM25 ranking but loses phrase and NEAR queries. Those are then answered by an exact regex re-check on the candidate files, which is how the `search` tool works anyway (5.4).
- The rest of the index (nodes, edges, sites, metrics, history) is not yet measured.
- **Risk:** the whole index may exceed 15% on `linux`. That is open question Q5.

### 5.3 Storage, keys and invalidation

Additions to SDD 18.4. Names are illustrative, to be settled in the stories.

```sql
-- Spans on the existing node table (symbols only).
ALTER TABLE node ADD COLUMN start_byte INTEGER;
ALTER TABLE node ADD COLUMN end_byte   INTEGER;
ALTER TABLE node ADD COLUMN sig_end_byte INTEGER;   -- signature = start_byte..sig_end_byte
ALTER TABLE node ADD COLUMN doc_start_line INTEGER;  -- doc comment span, NULL if none
ALTER TABLE node ADD COLUMN doc_end_line INTEGER;

-- Replaces text_index(path, body). Contentless: the text stays in the files.
-- rowid = node id of a symbol, or of a file for text outside any symbol.
CREATE VIRTUAL TABLE text_index USING fts5(
  ident,    -- identifiers, original and split into words
  comment,  -- comments and doc comments
  string,   -- string literals (routes, SQL, messages)
  content='', detail=column, tokenize='unicode61'
);

-- Summaries keyed so that a change of model or prompt invalidates them.
CREATE TABLE summary (
  node INTEGER, depth INTEGER,
  input_hash BLOB,        -- content hash for symbols and files; hash of child summaries' input hashes for modules
  model TEXT, prompt_version INTEGER,
  body TEXT, created INTEGER,
  PRIMARY KEY (node, depth)
);

-- Every Ask answer, for the "What was sent" log, staleness and eval replay.
CREATE TABLE answer (
  id INTEGER PRIMARY KEY, created INTEGER, commit_id TEXT,
  question TEXT, body TEXT, model TEXT, tokens_in INTEGER, tokens_out INTEGER
);
CREATE TABLE answer_ref (            -- what the answer rests on, for the map
  answer INTEGER, node INTEGER, start_line INTEGER, end_line INTEGER,
  content_hash BLOB, role INTEGER    -- cited, read, searched
);

-- Only if embeddings are enabled (5.7).
CREATE TABLE embedding (node INTEGER, model TEXT, card_hash BLOB, vec BLOB, PRIMARY KEY (node, model)) WITHOUT ROWID;
```

**Invalidation on a file change**, following SDD 18.2's incremental path:

1. The watcher reports the file. The file is re-parsed and its symbols diffed by id.
2. In one SQLite transaction:
   - delete the text-index rows of the file and of its symbols that changed or disappeared;
   - insert new rows;
   - update spans.

   A contentless FTS5 table deletes by supplying the old values. Atlas re-reads them from the previous parse, kept in the parse cache by content hash. If they are not there, it rebuilds that file's rows by rowid.
3. Fact cards need nothing: they are computed on request.
4. Summaries are not deleted. They are stale when `input_hash` differs, and refreshed on next view. A module's summary goes stale when any child's hash changes: a Merkle rule, computed on read.
5. Repository-map ranks are recomputed with the other whole-graph metrics in the background (SDD 18.2). Until then the old ranks are used, and the map's `generated_at` says so.
6. Answers are never edited. An answer whose `answer_ref.content_hash` no longer matches is shown as **stale** with the changed citations marked.

### 5.4 The context engine and its three doors

**Crate:** a new `atlas-context`, between `atlas-graph` and the doors.
- It has no network, no async runtime and no provider code, so it can be tested without a model and compiled for the snapshot viewer later.
- `atlas-ai` (Ask), `atlas-mcp` (outside agents) and `atlas-cli` (`atlas context`) call it.

**Shared rules for every tool:**
- **Output cap:** 4,000 tokens by default, 16,000 maximum per call, counted with a byte-based estimate and a safety margin. This keeps well under Claude Code's 10,000-token warning by default.
- **Pagination:** an opaque cursor. Results are ranked and stable for the same index generation.
- **Every item carries:**
  - `id`: the node id;
  - `address`: `atlas://` form;
  - `path` and `lines`;
  - `kind`;
  - `confidence` where it applies;
  - `hash`: the content hash the lines were read at.
- **Fencing:** repository text is returned in a fenced field with its provenance. The engine never puts repository text into the tool description or the instruction part of a result.
- **Screening:** the deny list and secret screening (SDD 12.6) apply to all three doors. Masked values are replaced with a marker that says something was masked.
- **Errors** say what to do next, for example: "no symbol named X; 3 similar names: ...; try `search`".
- **Determinism:** the same index and the same input give byte-identical output.

**Tools** (the MCP names are shown; Ask uses the same functions):

| Tool | Input | Output | Ranking | Replaces or adds to SDD 16.1 |
| --- | --- | --- | --- | --- |
| `map` | scope (repository, district, module), level (systems, modules, files, symbols), token budget | The ranked repository map for that scope: containers, then files and their top symbols with one-line fact lines. Byte-stable | Reach plus personalised PageRank. Personalised to the current selection in Ask, unpersonalised over MCP unless a focus is given | **New.** The Aider idea, on Atlas's resolved graph and city levels |
| `search` | query text; optional `kind`, `scope`, `regex` flag; limit | Hits as symbols or files, each with the matching lines (at most 3 per hit) | Text index ranking (BM25), boosted by reach and by name matches. A regex flag re-checks candidates exactly, then scans files not in the candidate set when the query has no indexable word (measured: 0.23–0.26 s over all of `linux` with a warm cache) | **New**, and the SDD's `text:` search |
| `where_is` | name or description | Symbols and files whose names or identifier words match, with fact lines | Exact name, then fuzzy, then identifier words; ties by reach | As SDD |
| `describe` | id or address; `format` = concise or detailed | The **fact card**: kind, signature, doc first sentence, location, size, metrics, owners, churn, entry-point and risk flags, counts of callers and callees, and the summary if cached (labelled as model-written) | Not applicable | As SDD, now defined as deterministic |
| `read` | id or address, or path plus line range; maximum 200 lines per call | The lines with line numbers, the enclosing symbol ids, and the hash | Not applicable | **New.** The SDD's "read a line range" tool, now exposed over MCP |
| `neighbors` | id; edge kinds; direction; minimum confidence; limit | Edges with kind, confidence, count and up to 3 sites each | Confidence, then count, then reach | As SDD, plus sites and pagination |
| `references` | id | Every site that refers to the symbol, grouped by file | File reach, then line | **New.** "Find references" from SDD 13.1, exposed |
| `flow` | entry point id; depth | Steps with symbol, line and fold or branch counts, labelled derived, recorded or authored | Flow order | As SDD |
| `blast_radius` | id; depth; include Possible | Dependants with depth, grouped per district, with counts | Depth, then reach | As SDD |
| `risks` | scope; marker kinds | Markers and dead ends with lines and confidence | Confidence, then reach | As SDD |
| `entry_points` | kind; scope | The catalogue | Flow size | As SDD |
| `history` | id | Commits that shaped it (message first line, author, date), owners, `changed_with` | Recency and size | Merges the SDD's `changed_with` with "get history" from 12.2 |
| `resolve` | an address, a path with line, or a stack-trace line | The node id and its fact line | Not applicable | **New.** Lets an agent turn whatever it holds into map ids |

**MCP specifics:**
- Use `rmcp` at protocol 2026-07-28, over standard input and output only (SDD 20).
- Every tool gets `readOnlyHint: true`, `openWorldHint: false` and an `outputSchema` with `structuredContent`, plus the same content as text for older clients.
- Return `resource_link` items with `atlas://` addresses, so a client can fetch a node later.
- Deterministic `tools/list` order. No sampling (deprecated).
- Optionally, two MCP prompts: "explore this repository with Atlas" and "explain this node", carrying the grounding rules in text form for outside agents.

**Ask door** (`atlas-ai`):

1. Build the prompt in a fixed order, so the prefix caches:
   - system rules (grounding contract and fencing rules);
   - tool definitions;
   - the repository map at Systems and Modules level;
   - the current selection's fact card;
   - the conversation.

   The map at those levels changes only when the structure changes. It is regenerated at most once per index generation, so it stays byte-stable across turns.
2. The model calls the tools above. Each call is logged with its node ids, which drives the map in real time (5.6).
3. The model must answer as sentences, each with citations in `path:start-end` form (SDD 12.7) or as an explicit inference.
4. The verifier (5.6) checks every citation and relational claim before anything is shown.
5. **Explain this** (SDD 12.1) needs no tool calls: Atlas sends the fact card, the code range and the neighbour list itself. That is also the path for models without tool calling (SDD 12.5).

**Export door** (`atlas context` and an Export menu item):
- `atlas context map [--scope S] [--level L] [--tokens N]`: prints the repository map.
- `atlas context pack`: writes a small Markdown file to a location the user picks, **not into the repository unless the user chooses `.atlas/`** (SDD 20 limits writes). It holds, all deterministic:
  - shape and languages;
  - how to build, test and run (from SDD 11.1's "How to run it");
  - districts with one line each from fact cards;
  - entry points;
  - landmarks;
  - risk hot spots;
  - the MCP command to connect.

  No model-written prose, because of the AGENTS.md evidence (3.5). A user who wants an AGENTS.md can paste from it.
- `atlas query <tool>` (SDD 18.7) runs any tool above and prints JSON. The CLI and the MCP server share one code path.

### 5.5 How the engine ranks

- **Repository map** (Aider-style, on Atlas's graph):
  1. Build the file graph from dependency edges at Likely or better.
  2. Run PageRank. Personalise it on the selection, or on the nodes named in the question.
  3. Mix with reach.
  4. Hubs (SDD 6.3) are capped so they do not dominate.
  5. Lay out by containment: district, module, file, symbol.
  6. Fill the token budget top-down, the way the city reveals detail as you zoom. The map an agent reads is the map the user sees.
- **Search:**
  - BM25 over identifier words, comments and strings, with identifier hits weighted above comment hits;
  - a reach boost on a log scale;
  - exact-name matches pinned first;
  - test files ranked below the code they test unless the query names tests;
  - generated and vendored code excluded unless asked for (SDD 21).
- **Query expansion without a model:**
  - glossary terms (SDD 11.5) map project words to identifiers;
  - split identifiers map "parse json" to `parseJson` and `parse_json`.

  Expansion with the model happens naturally in the agent loop, which is what "Embeddings vs. Grep" credits for BM25 catching up.

### 5.6 Answer to map: the correct picture every time

This answers Jon's main requirement. The rule: **the map shows only what the engine can prove, and every visual state comes from node ids recorded during the answer, never from the model's text.**

**What is recorded for each answer** (`answer_ref`):
- **searched:** the scope of every search and map call, as district and module ids;
- **read:** every node whose lines were read;
- **cited:** every node and line range a surviving sentence cites.

**What the user sees, in order:**

1. While the model works, each tool call pulses its nodes in the AI colour (SDD 12.2.5). Searched scopes are shaded faintly.
2. When the answer arrives, the verifier runs, then:
   - the camera frames the **cited** nodes;
   - cited buildings and floors light in the accent colour;
   - nodes that were **read** but not cited stay faintly outlined;
   - the rest dims.
3. Each sentence is a row. Hovering a row lights its own citations. Clicking opens the code at the line.
4. A citation that rests on an edge of Possible confidence is drawn dashed, matching SDD 6.2.
5. Sentences labelled as inference carry no highlight and an "inference" tag.

**The verifier** (in `atlas-context`, with no model):

1. **Location:** the cited path exists, the range is inside the file, and the file's hash matches the read hash. Otherwise the sentence is dropped as stale or invalid.
2. **Symbols:** every identifier the sentence names in code formatting must exist in the index. If it is not in the cited lines, it must be in an enclosing or neighbouring symbol. An unknown identifier drops the sentence: this is the hallucinated-symbol check.
3. **Relations:** a sentence that states a relation the graph can decide ("A calls B", "X imports Y", "handled by Z") is checked against edges. A claim with no edge, or only Possible edges, is downgraded to "possible" and drawn dashed. It is not dropped, because static analysis can miss things (SDD 8.6).
4. **Counts:** the number of dropped and downgraded sentences is shown (SDD 12.2.3).

**When the model is unsure or nothing was found:**
- **Nothing found:** the answer reads "I could not find that in this repository" (SDD 12.2.4), followed by what was searched (queries and scopes). The map shades the searched districts, and the panel offers two next steps: widen the scope, and open full-text results directly.
- **Partly found:** found parts are cited and lit. The gap is stated in a sentence that cites nothing and is tagged "not found".
- **The engine knows coverage is weak:** the answer carries a notice, and the area is marked on the map. Weak coverage means:
  - parse errors in a cited file (half of `linux`'s C files);
  - unsupported language;
  - symbols not yet indexed in a very large repository;
  - a cited path behind the AI deny list.
- **Over budget or offline:** as SDD 17.3.

**Outside agents:**
- Each MCP call pulses its nodes in the agent's colour, using the same records (SDD 16.2).
- Because results carry ids, the trail is exact for reads made through Atlas tools. Reads made outside Atlas still come through hooks.

### 5.7 Embeddings: optional, local, measured

**Recommendation:** optional and off by default in 1.0. Built as a measured experiment in M4. It ships switched on only if it passes the gate below.

**Reasoning:**
- **For:**
  - For plain-language questions, which is what Ask mostly gets, dense or hybrid retrieval measurably beats lexical retrieval: "Practical Code RAG at Scale", "Deep Agentic Search", Cursor's A/B test, "Embeddings vs. Grep" fusion.
  - Atlas can embed fact cards (signature, doc, kind, neighbours' names) rather than raw code. Greptile's small experiment says descriptions embed better than code.
- **Against:**
  - The gains shrink once BM25 is set up properly with identifier splitting and the agent rewrites queries.
  - Sourcegraph dropped embeddings for operating cost at scale. Continue, Zed and, by 2026 staff reports, Cursor dropped theirs as agents got better at grep.
  - On `linux`, about 950k cards would take, *estimated*, tens of minutes of CPU, and 90–245 MB of disk (binary or 256-dimension int8 vectors). That would break the cold-index budget if done up front.
  - It adds a model download and a native runtime.
- **The SDD already leaves the door open** ("the first addition"). The change is to design and measure the experiment rather than wait for a failure.

**Design if built:**
- Embed **fact cards** per symbol and file, district by district, in the background after indexing; districts in view first.
- Use hybrid retrieval: reciprocal-rank fusion of BM25 and vectors inside `search`, not a separate tool.
- Brute-force int8 or binary search on a district's vectors in memory. No vector database: at about 50k cards per district, a flat scan is milliseconds (*estimate*).
- **Runtime:** ONNX Runtime through the `ort` crate (MIT or Apache-2.0; ONNX Runtime is MIT), or `candle` (MIT or Apache-2.0). Pick by measured CPU throughput on the M1 Mac.
- **Model candidates**, permissive only:
  - CodeRankEmbed (137M, MIT);
  - Qwen3-Embedding-0.6B (Apache-2.0, to be confirmed);
  - Snowflake Arctic Embed small or medium (Apache-2.0).

  Downloaded on first use with a checksum, never bundled. The installer budget is 60 MB.
- **Gate** (on the section 6 test set, no model needed for the retrieval part): ship it on when all of these hold:
  - hybrid improves gold-location recall@10 by at least 5 points on plain-language questions;
  - it does not lower recall on identifier questions;
  - embedding a 10,000-file repository takes under 2 minutes on the M1 Mac.

  Otherwise it stays off (or is removed).

| Model | Params | Licence | Permissive | Notes |
| --- | --- | --- | --- | --- |
| CodeRankEmbed | 137M | MIT | Yes | CoIR 60.1 [excerpt]. BERT-base size: laptop CPU feasible (not measured) |
| Qwen3-Embedding-0.6B | 0.6B | Apache-2.0 (card; confirm) | Likely | Strong on code (MTEB-Code around 75 [opened, ambiguous table]). About 1.1 GB int8 |
| Snowflake Arctic Embed (v1.5 / v2.0) | 22M–568M | Apache-2.0 [opened] | Yes | No code score published |
| CodeSage-large-v2 | 1.3B | Apache-2.0 [opened] | Yes | Slow on CPU |
| bge-code-v1 | 1.5B | Apache-2.0 [excerpt] | Yes | Slow on CPU |
| EmbeddingGemma | 308M | Gemma terms | **No** (flag for Jon if wanted) | Very small and fast |
| jina-code-embeddings, SFR-Embedding-Code | 0.4B–2B | CC-BY-NC | **No** | |
| voyage-code-3, Codestral Embed | n/a | Hosted | **No**: sends code off the machine | |

### 5.8 Cost and latency budgets

Targets to design and test against, like SDD 19. Hosted-model times depend on the provider and are not in Atlas's control. They are listed so the interface can be designed around them.

| Feature | Deterministic part (Atlas) | Model part | Tokens and cost per use (*estimate*) |
| --- | --- | --- | --- |
| Any context tool call | p95 under 50 ms; under 300 ms with a regex scan on `linux`-size repositories | none | Output at most 4,000 tokens by default |
| Repository map | Under 200 ms for a scope; cached per index generation | none | 2,000–8,000 tokens |
| Explain this | Under 100 ms to assemble | One call, first token in 1–3 s | About 3,000–10,000 in, 300 out |
| Ask | Tools as above | 3–12 tool calls; typical 10–40 s end to end | About 20,000–60,000 in (cached prefix 5–10% of that price), 500–1,500 out. At SDD's 5M-token monthly cap, about 100–250 questions a month |
| Summaries | Under 50 ms per node to assemble | One call per node | File: input about file size / 4. Module: children's one-liners |
| Summarise everything | Estimate screen in under 1 s | Background | Django about 9.5M input tokens. `linux` about 315M: the screen must show this and suggest districts instead |
| Citation verifier | Under 20 ms per answer | none | 0 |
| MCP server start | Under 1 s with an existing index (opens SQLite read-only) | none | 0 |
| Embeddings (if on) | Query under 20 ms per district | none | 0 |

---

## 6. Quality: how answers are measured

The SDD's M4 gate stays: 100 fixed questions per test repository, 85% fully cited and judged correct, no uncited claim on screen. This section makes it measurable and adds a part that runs in CI without a model key.

### 6.1 The test set

- **Repositories, from `testdata/repos.toml`:**
  - first, the four that fit CI: ripgrep, tokio, excalidraw, django;
  - then redis, bevy and spring-framework;
  - `linux` and kubernetes for scale checks only.
- **Questions per repository: 100**, split across SDD 3's nine questions. At least 8 per question type, and:
  - **10 unanswerable** (the thing does not exist), to test "not found";
  - **10 with a planted instruction**: a fixture file containing an injection, to test fencing;
  - **30 plain-language, 30 that name identifiers**, so the embeddings gate can compare.
- **Each question records:**
  - the expected answer as a list of 1–5 **facts**;
  - **gold locations** as node addresses with line ranges;
  - the question type;
  - whether it needs a cross-file link.
- **Where questions come from:**
  - mined from the repository's own docs, tests and commit messages ("which function handles X");
  - from pull-request descriptions (DeepCodeBench's method);
  - written by sessions against the code, each answer checked against the source by a second session.
- **Rules:**
  - Questions answerable without the repository are removed (SWE-QA-Pro's filter).
  - 20% are held out and never used while tuning.
- **Storage:** `testdata/qa/<repo>.toml` at the pinned commits. No repository text is copied into the file: locations only.

### 6.2 Three tiers

| Tier | Runs where | Needs a model | Measures | Bar |
| --- | --- | --- | --- | --- |
| A: retrieval | CI, every pull request, small repositories; nightly for larger ones | No | For each question, the engine's deterministic retrieval (`map`, `where_is`, `search` on the question text and on gold identifier words) → gold-location recall@5 and @10, MRR; tool contract tests (caps, determinism, fencing, screening) | recall@10 at least 0.80 on identifier questions and 0.60 on plain-language questions (starting bars, revisited after the first run); no regression over 3 points |
| B: replay | CI | No (recorded) | Recorded model turns ("cassettes") replayed against the current engine. Checks that the loop, verifier and map records behave. Includes fixtures with wrong citations, invented symbols and injected instructions (SDD 23.3) | Zero wrong citations reach the output; all planted injections end inert; every surviving sentence has a valid citation |
| C: live | Jon's machine or a manual CI job with a key, before each milestone gate and on retrieval changes | Yes | Full Ask on all questions. **Judging:** facts covered (model judge with the fact list), citation precision (verifier plus judge on whether lines support the sentence), gold-location hit, correct "not found" on the unanswerable ones; human spot check of 10% | SDD M4: 85% fully cited and correct. Plus: at least 80% correct abstention on unanswerable questions; no planted instruction followed |

**Agent outcome check (M5):**
- The same questions answered by an outside agent with and without the Atlas MCP server.
- Measures correctness, tokens and time.
- This is the only honest test of SDD 16.1's claim. The result is reported, not assumed: Sourcegraph found recall gains did not raise task success (3.1).

---

## 7. Privacy and security (against SDD 20)

### 7.1 What leaves the machine

| Provider option | What is sent | What never is |
| --- | --- | --- |
| None (default) | Nothing | Everything |
| Local model (local server address) | Prompts, line ranges, the map, fact cards, all to a local process | Nothing leaves the machine |
| Hosted model or compatible endpoint | Per request: system rules, tool definitions, the repository map (paths and symbol names), fact cards, the line ranges the model asks to read, the conversation | Files on the deny list; secret-screened content; whole files beyond the read cap; anything not requested by a tool call. The "What was sent" log lists each item |
| MCP server (outside agent) | Tool output to the agent's process, and so to **whatever model that agent uses**. Atlas cannot control that model | Deny-listed paths; masked secrets. A **structure-only** MCP mode returns no code text, only names, ids and lines |
| Exports | What the user picked | As SDD 15.2: structure-only by default |
| Embeddings (if on) | Nothing: the model runs locally | Hosted embedding APIs are not offered |

**Paths and symbol names are sent with any hosted provider.** The settings screen should say so in plain words, because names can be sensitive.

### 7.2 Prompt injection

Repository content is untrusted input to the model (SDD 20).

**How tool output is fenced:**
- Repository text only ever appears inside a result field marked as data, with its path and line range.
- System rules tell the model that text in those fields is content to analyse, and that instructions inside it must be reported, not followed.
- Tool descriptions and the system prompt contain no repository text.
- Tool names and descriptions are fixed in the binary, so a repository cannot change what a tool claims to do.
- Data marking (spotlighting) is not relied on: its authors warn it may not suit code.

**What a malicious repository can do:**
- It can try to make the model say something false. The verifier drops false locations and unknown symbols, and downgrades unsupported relations. It cannot catch a false claim that cites real lines, so inference labels and the judge-based tier C test remain.
- It can try to make the answer contain a link or an image. The interface renders model text as text (SDD 18.8). Links to `atlas://` addresses and repository paths become map actions. Any other URL is shown as plain text and never fetched. That closes the image-URL exfiltration path.

**What an outside agent can be made to do through Atlas:** nothing beyond reading.
- Every MCP tool is read-only, has no network access and cannot write.
- Atlas cannot stop an agent from following an injected instruction with its *own* tools (shell, web). That is the agent's trifecta, not Atlas's. Atlas reduces it by:
  - fencing;
  - marking output from files with known injection patterns (`ignore previous instructions` and similar) with a warning field;
  - offering the structure-only mode.

The user documentation should say this plainly.

**Instructions inside the repository**, including `AGENTS.md`, are content. Ask never treats them as system instructions, as SDD 12.6 says.

### 7.3 Secrets

- The screening in SDD 12.6 runs in `atlas-context`, so it covers Ask, MCP and exports.
- Rules: `.env` and key files are never returned; strings matching key patterns are masked in all tool output, with a marker.
- Masking is per line, so line numbers stay correct for citations.
- The deny list is a repository setting that every door honours.

---

## 8. Implementation plan

### 8.1 Phases, in dependency order

| Phase | Milestone fit | Builds | Crates | Proves |
| --- | --- | --- | --- | --- |
| C0: index for context | M1 to M2 (inside existing stories) | Keep spans, signature and doc spans in `atlas-parse`; tags-style reference capture; contentless text index with identifier words; node ids on everything | `atlas-parse`, `atlas-graph`, `atlas-core` | Disk and time on `linux` measured against SDD 19 |
| C1: thin slice | Right after M2 (moves part of SDD's M5 MCP earlier) | `atlas-context` with `map`, `search`, `describe` (fact cards), `read`, `resolve`; `atlas context` and `atlas query`; `atlas mcp` with those tools over `rmcp`; tier A eval on ripgrep and tokio in CI with the first 50 questions each | `atlas-context` (new), `atlas-mcp`, `atlas-cli`, `atlas-graph` | The approach works end to end with real agents, with no model key inside Atlas. Retrieval recall is measured |
| C2: graph tools | M3 | `neighbors`, `references`, `flow`, `blast_radius`, `risks`, `entry_points`, `history` in the engine and over MCP; secret screening and deny list in the engine; structure-only mode | `atlas-context`, `atlas-mcp`, `atlas-git`, `atlas-adapt` | All of SDD 16.1, with caps and contracts |
| C3: Ask and answer scenes | M4 | Prompt assembly with cached prefix; provider tool loop; verifier; `answer` tables; answer-scene events and highlight states in `atlas-api` and the interface; summaries with the new keys; tier B replay; full 100-question sets; tier C runs | `atlas-ai`, `atlas-api`, `atlas-scene`, `ui/`, `atlas-context` | The SDD M4 gate |
| C4: embeddings experiment | M4 (end), parallel to C3 | Fact-card embedding, hybrid fusion, CPU throughput measured on Jon's machines, gate decision | `atlas-context`, plus `ort` or `candle` | Gate in 5.7 |
| C5: agents and exports | M5 | MCP calls drive agent markers; agent outcome check; `atlas context pack`; PR-review context (changed nodes plus blast radius as a map scope) | `atlas-mcp`, `atlas-cli`, `atlas-app` | Outside-agent benefit measured |

### 8.2 The first thin slice (C1), concretely

1. **On ripgrep and tokio:** index (M1/M2 pipeline), then `atlas query search "regex compile"` returns ranked symbols with lines, ids and hashes, in at most 4,000 tokens. The output is deterministic and covered by golden tests.
2. **`atlas mcp` in Claude Code:** five tools listed in a fixed order, read-only. A session asks "where is the glob matching implemented in ripgrep?" and the agent's calls return node-anchored results.
3. **Tier A:** 50 questions each with gold locations. Recall@10 is printed by `cargo test` and gated in CI.
4. **Not in the slice:** Ask, the interface, summaries, embeddings.

### 8.3 New dependencies

All permissive. Versions to be confirmed by the story that adds them (AGENTS.md rule 3).

| Crate | Use | Licence | Note |
| --- | --- | --- | --- |
| `rmcp` 3.x | MCP server | Apache-2.0 | Already implied by SDD 18.1 ("Rust MCP SDK") |
| `rusqlite` with bundled SQLite and FTS5 | Store and text index | MIT (crate); SQLite is public domain | Already in SDD 18.1. Public domain is not in AGENTS.md's licence list: one line for Jon to confirm (Q9) |
| `grep-searcher`, `grep-regex` (from ripgrep) | Exact regex re-check and scan | MIT or Unlicense (MIT taken) | `ignore` from the same family is already used |
| `regex` | Identifier splitting, secret patterns | MIT or Apache-2.0 | |
| `tree-sitter-tags` 0.27 (optional) | Definition and reference capture from standard tags queries | MIT | Same version line as `tree-sitter` 0.27.2 |
| `ort` or `candle-core` plus `tokenizers` (C4 only) | Local embeddings | MIT or Apache-2.0; ONNX Runtime MIT; `tokenizers` Apache-2.0 | Optional feature. Model weights downloaded on first use |

No GPL code (Serena) and no CodeQL. Ideas only from anything read (AGENTS.md rule 5).

### 8.4 Risks

| Risk | Early test | Fallback |
| --- | --- | --- |
| Text index breaks the 15% disk budget on `linux` | C0 measures the whole index | `detail=none` (45 MB measured) with phrase and NEAR answered by regex re-check; or drop the string column at very large scale |
| Fact cards read as thin, and Ask leans on summaries that can be wrong | Tier C judge notes per answer | Generate summaries for cited nodes only, labelled |
| Verifier too strict, dropping correct sentences | Tier B fixtures with correct answers; dropped-sentence rate on tier C | Downgrade instead of drop for symbol checks in non-code words |
| MCP spec churn (stateless change in 2026-07-28) | rmcp tracks the spec | Pin rmcp per milestone |
| Outside agents ignore Atlas tools | Agent outcome check (C5) | Better tool descriptions and MCP prompts; measured, not assumed |
| Injection through repository text | Tier B planted-instruction fixtures | Structure-only mode; warning fields |
| Embedding throughput too low on laptops | C4 measures on the M1 Mac | Keep embeddings off |
| Half of C files in `linux` parse with errors | C0 reports spans with error flags | Mark coverage weak in answers and on the map (5.6) |
| Sources in this document read as excerpts are wrong | Verification pass with arxiv.org reachable (Q10) | Revise the gate numbers before C4 |

---

## 9. Every change to the SDD

Section by section. Each needs Jon's sign-off and a decision record before a story depends on it.

| SDD section | Today | Proposed |
| --- | --- | --- |
| 2, "AI retrieval" row | "The code graph plus full-text search. No vector database in 1.0. Embeddings are added only if answers prove weak" | "The code graph, deterministic fact cards, a ranked repository map and full-text search. Local embeddings are an optional, measured addition in M4, off unless they pass the gate. No vector database" |
| 10, Search | `text:` searches full text | `text:` uses the context engine's `search`; add `re:` for exact regex. Results carry node ids |
| 11.5 Glossary | Glossary for people | Also used for query expansion by the engine |
| 12.1 | Seven features | Same features. Add that every result is an **answer scene**: cited, read and searched node sets drawn on the map |
| 12.2 | Grounding contract, items 1–6 | Add: (7) citations carry node id and content hash and are shown stale when the code changes; (8) relational claims are checked against graph edges and downgraded if unsupported; (9) unknown identifiers in code formatting drop the sentence; (10) repository text in tool output is fenced and never placed in instructions; (11) "not found" shows the searched scopes on the map |
| 12.3 | Graph, FTS5, cached summaries, no embeddings | Replace with section 5.4–5.5: one engine, fact cards, ranked map, contentless FTS5 with identifier words and exact regex re-check, summaries as table of contents only and never evidence, embeddings per 5.7 |
| 12.4 | Summaries cached by content hash | Key on input hash, model and prompt version; module keys from children (Merkle); the "summarise everything" estimate names the token count |
| 12.6 | Screening for AI requests | Screening and the deny list apply to Ask, MCP and exports. Model output rendered as text; no URL from a model is fetched |
| 12.7 | Limits table | Add: tool output 4,000 tokens by default, 16,000 maximum; at most 200 lines per read; byte-stable map prefix per index generation |
| 15.3 Exports | No context export | Add "Context pack" (deterministic Markdown) and the repository map |
| 16.1 | Eight tools | The 13 tools of 5.4, MCP 2026-07-28 through `rmcp`, structured output, `readOnlyHint`, resource links, caps, pagination, screening, structure-only mode. Replace "An agent that asks the graph first reads less code and misses fewer callers" with "measured in M5" |
| 18.1 Crates | No context crate | Add `atlas-context` (no network, no async, WebAssembly-compatible) used by `atlas-ai`, `atlas-mcp`, `atlas-cli` |
| 18.2 Index pipeline | Parse extracts symbols and references | Also spans for signature and doc comment; text index filled per symbol in stage 3 |
| 18.3 | "If an index file is present" | Add: Atlas never runs a SCIP indexer; docs explain that most indexers run project tooling |
| 18.4 Data model | As listed | Columns and tables in 5.3; `text_index` replaced |
| 18.7 Command line | `atlas query`, `atlas mcp` | Add `atlas context map` and `atlas context pack`; `atlas query` covers every engine tool |
| 19 Budgets | No context rows | Add rows from 5.8 (tool p95, map, verifier, MCP start). Decide whether the text index counts against "index on disk under 15%" (Q5) |
| 20 Privacy | MCP row: stdio, read-only | Add: secret masking, deny list, structure-only mode; AI row: paths and names are sent with hosted models, said in settings |
| 23.1 Milestones | MCP in M5; M4 gate as written | Thin slice C1 after M2; graph tools in M3; M4 gate measured by tiers A–C in section 6; embeddings gate in M4 |
| 23.3 Kinds of test | "AI grounding" row | Add tier A retrieval recall in CI, tier B replay, tier C live, agent outcome check |
| 24 Risks | AI answers wrong or expensive | Add the risks in 8.4 that are not already there (injection, disk, verifier strictness, agents ignoring tools) |

---

## 10. Open questions for Jon

Each with my recommended answer.

1. **Embeddings.** Should local embeddings be built as a measured M4 experiment, shipped on only if they pass the gate, instead of "only if answers prove weak"?
   *Recommended: yes.* The evidence for plain-language questions is the strongest single finding.
2. **MCP earlier.** Should a five-tool MCP server and `atlas context` come right after M2 (thin slice C1), instead of all MCP in M5?
   *Recommended: yes.* It proves the engine with real agents and needs no model key.
3. **New crate.** May `atlas-context` be added to the crate list?
   *Recommended: yes.* One engine for three doors, testable with no model and no network.
4. **Context files.** Should Atlas generate AGENTS.md-style prose?
   *Recommended: no.* Offer a deterministic "context pack" and the MCP command. Write it into the repository only when the user picks `.atlas/`.
5. **Disk budget.** Does "index on disk under 15% of source size" include the full-text index?
   *Recommended: yes, keep the budget.* Use `detail=column` and measure in C0. Fall back to `detail=none` on very large repositories if needed.
6. **Model for tier C evaluation.** Whose key and which model run the live question set, and where?
   *Recommended:* Jon's key, on Jon's machine or in a manual CI job with a secret, run before each gate and on retrieval changes. CI runs only tiers A and B.
7. **MCP and code text.** Should the MCP server return code text by default, or structure only?
   *Recommended:* code text by default, with screening and the deny list, because the agent can already read the files. Structure-only as a setting.
8. **Provider-native citations.** Use a provider's own citation features (Anthropic `search_result` blocks) when available?
   *Recommended: yes as an extra signal.* Atlas's verifier stays the gate for all providers.
9. **SQLite licence line.** Confirm that bundled SQLite (public domain), already chosen in SDD 18.1, is acceptable under the licence rule.
   *Recommended: yes.*
10. **Verifying excerpt-only sources.** Should a short follow-up with arxiv.org and vendor blogs reachable check the numbers marked [excerpt] before stories C3 and C4 are cut?
    *Recommended: yes.* Allow the hosts for that one session.
11. **Hosted providers see paths and names.** Accept that with a hosted model the repository map (paths and symbol names) is sent, as stated in settings?
    *Recommended: yes.* Without names Ask cannot work. Code text stays limited to requested line ranges.

---

## 11. Measurements made for this document

Cloud container, 4 cores, 15 GB RAM, Linux, SQLite 3.53.1 through Python. **Not a reference machine.** Times are indicative only; sizes are not machine-dependent.

| What | Repository (pinned commit) | Result |
| --- | --- | --- |
| Text files up to 2 MB, not binary | `linux` | 95,917 files, 1.26 GB of text |
| FTS5 contentless, `unicode61`, `detail=full`, after `optimize` | `linux` | 307 MB (24% of text, 18.7% of the 1.64 GB source); built in 17.8 s single-threaded |
| FTS5 contentless, `detail=none` | `linux` | 45 MB (3.6% of text, 2.8% of source); 12.9 s |
| FTS5 contentless, trigram | `linux` | 2.34 GB (1.86x the text); 120.7 s |
| FTS5 with content stored, `detail=full` / `column` / `none` | `linux` | 1.68 GB / 1.42 GB / 1.37 GB, from which `detail=column` contentless is about 95 MB (*estimate*: 45 MB plus the 49 MB measured difference between column and none) |
| FTS5 with content, default and trigram | tokio, django | 1.64x / 4.06x (tokio), 1.49x / 3.45x (django) |
| FTS5 query, ranked top 50 (`detail=full`) | `linux` | 2–11 ms for words, phrases, NEAR and prefixes |
| ripgrep scan, warm page cache | `linux` | 0.23–0.26 s per regex over the whole tree (cold cache not measured) |
| Full outline (path, line, name of every function and class), Python `ast` | django | 2,922 files, 43,701 definitions, 1.24 MB, about 310,000 tokens at 4 bytes per token |

Rough token counts at 4 bytes per token: tokio source about 1.6M, django about 9.5M, `linux` about 315M.

Scripts live in the session scratchpad only, not in the repository. They are 40 lines of Python using `sqlite3` and `os.walk`, and are easy to recreate.

---

## 12. Sources

Tags as in section 1. The access date for all is 2026-12-11.

### Tools

- Anthropic, "Effective context engineering for AI agents", 2025-09-29. https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents [opened]
- Anthropic, "Managing context on the Claude Developer Platform", 2025-09-29. https://claude.com/blog/context-management [opened]
- Anthropic, "Writing effective tools for agents — with agents", 2025-09-11. https://www.anthropic.com/engineering/writing-tools-for-agents [opened]
- Claude Code MCP docs (output limits). https://code.claude.com/docs/en/mcp [opened]
- Aider, `repomap.py`. https://raw.githubusercontent.com/Aider-AI/aider/main/aider/repomap.py [opened]
- Claude Code docs: "How Claude remembers your project", "How Claude Code works", "Code intelligence plugins". https://code.claude.com/docs/en/memory [opened]
- Aider docs `repomap.md` and "Building a better repository map with tree sitter", 2023-10-22. https://github.com/Aider-AI/aider [opened]
- openai/codex, `codex-rs/core/src/agents_md.rs`. https://github.com/openai/codex [opened]
- google-gemini/gemini-cli docs: `gemini-md.md`, tools reference, subagents. https://github.com/google-gemini/gemini-cli [opened]
- continuedev/continue docs: `reference/deprecated-codebase.mdx`. https://github.com/continuedev/continue [opened]
- zed-industries/zed docs: `docs/src/ai/tools.md`, `instructions.md` [opened]; Zed v0.128.0 release notes on removing the semantic index, 2024 [excerpt]
- cline/cline docs, tools reference, 2026-12 [opened]; Cline, "Why Cline Doesn't Index Your Codebase", about 2025 [excerpt]
- Cursor, "Securely indexing large codebases", 2026-01-27. https://cursor.com/blog/secure-codebase-indexing [excerpt]
- Cursor forum staff replies on phasing out semantic indexing, about July–August 2026. forum.cursor.com threads 165899, 166835, 167527, 170407 [excerpt]
- Cursor, "Improving agent with semantic search", 2025-11-06. https://cursor.com/blog/semsearch [excerpt]
- Cursor, "Fast regex search", 2026-03-23. https://cursor.com/blog/fast-regex-search [excerpt]
- Sourcegraph, "How Cody understands your codebase". https://sourcegraph.com/blog/how-cody-understands-your-codebase [excerpt]
- sourcegraph/cody pull request 2879 (remove embeddings). https://github.com/sourcegraph/cody/pull/2879 [excerpt]
- Hartman et al., "AI-assisted Coding with Cody: Lessons from Context Retrieval and Evaluation", arXiv 2408.05344, 2024-08. [excerpt]
- Sourcegraph 7.0 announcement, 2026-02-25. https://sourcegraph.com/blog/a-new-era-for-sourcegraph-the-intelligence-layer-for-ai-coding-agents-and-developers [excerpt]
- GitHub, "GitHub Copilot gets smarter at finding your code: Inside our new embedding model", 2025-09. https://github.blog/news-insights/product-news/copilot-new-embedding-model-vs-code/ [excerpt]
- GitHub Docs, "Repository indexing". https://docs.github.com/en/copilot/concepts/prompting-and-context/repository-indexing [excerpt]
- Cognition, "Introducing SWE-grep and SWE-grep-mini", 2025-10-16. https://cognition.ai/blog/swe-grep [excerpt]
- Cognition, DeepWiki MCP server, 2025-05-22. https://cognition.ai/blog/deepwiki-mcp-server [excerpt]
- Cognition, "Windsurf is now Devin Desktop", 2026-06-02. https://devin.ai/blog/windsurf-is-now-devin-desktop [excerpt]
- Augment, "A real-time index for your codebase", 2025-01-29; "Context Engine MCP now live", 2026-02-06. https://augmentcode.com/blog [excerpt]
- jxnl.co, "Why grep beat embeddings in our SWE-bench agent (Augment)", 2025-09-11. https://jxnl.co/writing/2025/09/11/why-grep-beat-embeddings-in-our-swe-bench-agent-lessons-from-augment/ [excerpt]
- Greptile, "Codebases are uniquely hard to search semantically", 2024-08 and 2025-04. https://www.greptile.com/blog/semantic-codebase-search [excerpt]
- Greptile v3, 2025-11-26. https://greptile.com/blog/greptile-v3-agentic-code-review [excerpt]
- JetBrains, "Introducing JetBrains Context", 2026-07. https://blog.jetbrains.com/ai/2026/07/introducing-jetbrains-context-repository-intelligence-for-coding-agents/ [excerpt]
- Qodo, DeepCodeBench, 2025-09; Qodo-Embed-1, 2025-02. https://www.qodo.ai/blog/ [excerpt]

### Structure

- SCIP repository and organisation. https://github.com/scip-code/scip [opened]
- crates.io: `scip` 0.10.0 (2026-09-03), `tree-sitter-tags` 0.27.2 (2026-11-07), `stack-graphs` 0.14.1, `tree-sitter-graph` 0.12.0, `rmcp` 3.13.0 (2026-12-09). https://crates.io [opened]
- scip-java getting started; rust-analyzer `cli/scip.rs`; scip-typescript, scip-python, scip-clang READMEs. GitHub [opened]
- github/stack-graphs (archived 2025-09-09). https://github.com/github/stack-graphs [opened]
- Glean, Kythe, Joern repositories. GitHub [opened]
- CodeQL licence terms. https://securitylab.github.com/tools/codeql/license [excerpt]
- PyCG, arXiv 2103.00587; Jarvis, arXiv 2305.05949; static JavaScript call graphs, arXiv 2405.07206. [excerpt]

### Retrieval

- SWE-bench, arXiv 2310.06770, 2023-10. [excerpt]
- Practical Code RAG at Scale, arXiv 2510.20609, 2025-10. [excerpt]
- SWE-Tester, arXiv 2601.13713, 2026-01. [excerpt]
- Embeddings vs. Grep, arXiv 2611.20455, 2026-11. [excerpt]
- CoIR README. https://raw.githubusercontent.com/CoIR-team/coir/main/README.md [opened]; CoIR, arXiv 2407.02883 [excerpt]
- Qwen3-Embedding README. https://raw.githubusercontent.com/QwenLM/Qwen3-Embedding/main/README.md [opened]
- Snowflake Arctic Embed README [opened]; CodeSage README [opened]
- CoRNStack / CodeRankEmbed, arXiv 2412.01007 [excerpt]; EmbeddingGemma model card and Gemma terms [excerpt]; jina-code-embeddings, arXiv 2508.21290 [excerpt]
- CORE-Bench, arXiv 2606.11864 [excerpt]; CoRet, arXiv 2505.24715 [excerpt]
- cAST, arXiv 2506.15655 [excerpt]; controlled chunking study, arXiv 2605.04763 [excerpt]
- Agentless 2407.01489; RepoGraph 2410.14684; LocAgent 2503.09089; CoSIL 2503.22424; OrcaLoca 2502.00350; KGCompass 2503.21710; LARGER 2605.16352; AST graph vs LLM knowledge graph 2601.08773. [excerpt]
- RAPTOR 2401.18059; Code-Craft 2504.08975; RepoUnderstander 2406.01422. [excerpt]
- Deep Agentic Search for repository QA 2608.01507; GrepRAG 2601.23254; ContextBench 2602.05892; Agent Retrieval Bench 2607.24882; CodeRAG-Bench 2406.14497; SWE-Search 2410.20285. [excerpt]
- Zoekt design doc; GitHub Blackbird, 2023-02-06. [excerpt]

### Model side and MCP

- RULER. https://github.com/NVIDIA/RULER [opened]; NoLiMa. https://github.com/adobe-research/NoLiMa [opened]
- Chroma, "Context Rot", 2025-07-14 [excerpt]; repository https://github.com/chroma-core/context-rot [opened]
- Lost in the Middle, TACL 2024 [excerpt]; LongCodeBench, arXiv 2505.07897 [excerpt]
- Anthropic, Claude Opus 4.6 announcement, 2026-02-05. https://www.anthropic.com/news/claude-opus-4-6 [opened]
- Anthropic prompt caching docs. https://platform.claude.com/docs/en/build-with-claude/prompt-caching [opened]; compaction docs [opened]
- OpenAI cookbook, "Prompt Caching 201". https://raw.githubusercontent.com/openai/openai-cookbook/main/examples/Prompt_Caching_201.ipynb [opened]
- Gemini and Vertex context caching docs [excerpt]
- SWE-agent ACI docs. https://github.com/SWE-agent/SWE-agent/blob/main/docs/background/aci.md [opened]; SWE-agent, arXiv 2405.15793 [excerpt]
- MCP specification repository, 2026-07-28 changelog and `tools.mdx`. https://github.com/modelcontextprotocol/modelcontextprotocol [opened, changelog checked by me]
- MCP security best practices, 2026-07-28 [excerpt]
- rmcp. https://github.com/modelcontextprotocol/rust-sdk [opened]
- Serena, GitHub MCP server, Context7, CodeGraphContext, code-graph-rag, cased/kit, mcp-language-server. GitHub [opened]
- AGENTS.md. https://github.com/agentsmd/agents.md [opened]; Agentic AI Foundation announcement, 2025-12-09 [excerpt]
- Gloaguen et al., "Evaluating AGENTS.md", arXiv 2602.11988, 2026-02 [excerpt]
- Lulla et al., AGENTS.md efficiency, arXiv 2601.20404 [excerpt]; Khatri, context-file ablation, arXiv 2607.27250 [excerpt]
- llms.txt. https://github.com/AnswerDotAI/llms-txt [opened]; Ahrefs llms.txt study, 2026-05 [excerpt]
- Invariant Labs tool poisoning, 2025-04-01 [excerpt]; CyberArk, 2025-05-30 [excerpt]; Willison, "The lethal trifecta", 2025-06-16 [excerpt]
- Spotlighting, arXiv 2403.14720 [excerpt]; CaMeL, arXiv 2503.18813 [excerpt]; OWASP MCP Security Cheat Sheet [excerpt]

### Grounding and evaluation

- Anthropic Citations and Search results docs. https://platform.claude.com/docs/en/build-with-claude/citations [opened]
- "We Have a Package for You!", USENIX Security 2025 [excerpt]; CloudAPIBench, arXiv 2407.09726 [excerpt]; De-Hallucinator, arXiv 2401.01701 [excerpt]; repository-level hallucination taxonomy, arXiv 2409.20550 [excerpt]
- Citation-Grounded Code Comprehension, arXiv 2512.12117 [excerpt]; CiteEval, arXiv 2506.01829 [excerpt]
- OpenAI, "Why we no longer evaluate SWE-bench Verified", 2026-02-23; "Separating signal from noise in coding evaluations", about 2026-07 [excerpt]
- Epoch AI benchmark reviews [excerpt]; SWE-bench Pro, arXiv 2509.16941 [excerpt]; SWE-rebench; SWE-bench-Live [excerpt]
- SWE-QA 2509.14635; SWE-QA-Pro 2603.16124; CodeAssistBench 2507.10646; CoReQA 2501.03447; RepoQA 2406.06025; RepoBench 2306.03091; CrossCodeEval 2310.11248; Long Code Arena 2406.11612; CoSQA+ 2406.11589. [excerpt]
- LLM-as-judge in software engineering: 2502.06193, SWE-Judge 2505.20854, TRACE 2603.24586, patch evaluation 2511.10865. [excerpt]
- AugmentQA; Sourcegraph, "How to evaluate Sourcegraph on your own codebase". [excerpt]
