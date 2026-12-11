# Codebase context for language models: research and a plan for Atlas

Issue #54. Research and design only. Written 11 December 2026. Sources first read only as excerpts were checked against the primary pages and papers on 11 December 2026 (issue #149). Section 13 lists every correction, what it touches, and the important work added since. Text changed by that check is marked *(corrected, 13)*, and newly added work is marked **[new]**.

Nothing here changes the SDD. Section 9 lists every place the plan would change or add to it, and section 10 the questions for Jon. Both need Jon's decision before stories are cut.

---

## Summary

**What the field has learned.**

- No retrieval method wins alone. Measured results point the same way:
  - Plain keyword search (BM25) over whole words is competitive for code-to-code lookups. *(corrected, 13: the study behind this did not split identifiers.)*
  - Embeddings help most when a person asks in plain language, but only with stronger encoders, and the gap shrinks inside an agent loop that rewrites queries. *(corrected, 13)*
  - Combining the two beats either one.
  - A cheap graph built by static analysis (imports, calls) has added roughly 2–14 points to finding the right code in published tests. It helps most when its neighbours are shown inside ordinary search results. Offered as a separate tool, it has sometimes done worse than plain grep with strong models, and an independent study found no gain from it once an embedding tool was present. The one direct comparison of a model-built graph (a small study) found it 9–21x more expensive end to end and no better. Evidence on model-written summaries is too thin to judge. *(corrected, 13)*
- Shipping tools converged on an agent loop: the model calls search, read and structure tools step by step, instead of receiving one big retrieved blob.
  - Sourcegraph dropped embeddings (February 2024) for keyword search ranked by an adapted BM25 plus other signals. Its stated reasons were privacy (code sent to a third party), upkeep and scale. *(corrected, 13)*
  - Cognition trained small, fast search agents.
  - Claude Code, Codex CLI, Gemini CLI, Cline and Zed use no code index at all.
  - GitHub kept embeddings as one tool among several.
  - Cursor measured that adding semantic search to grep beat grep alone (November 2025). It added a local regex index ("Instant Grep") from November 2025, and its March 2026 post still treats semantic indexes as current. Forum replies said to report a phase-out in mid-2026 could not be opened, and no official Cursor page says so. *(corrected, 13)*
  - In 2026 several vendors began selling their context engine as an MCP server any agent can call.
- Long context windows do not remove the need to choose. Every independent benchmark shows quality falling as input grows.
  - Even small test repositories are too big to paste: tokio's source is about 1.6 million tokens. A bare list of django's functions and classes is about 310,000.
- Context files: measured studies (2026) found that AGENTS.md files do not generally improve coding-agent success and raise cost. Model-written ones slightly lower success. Human-written ones gave a small gain that was not statistically significant. Repository overviews in them did not help. *(corrected, 13)*
- **[new]** The first independent, controlled tests of code-structure tools for agents appeared in 2026 (3.10). They are mixed to negative on cost: one popular code-graph MCP server raised agent cost by 8–28% with no gain in success.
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

- This session's network blocked arxiv.org, huggingface.co and most vendor blogs. About half the sources were read only as search-engine excerpts. A follow-up session (issue #149) checked them against the primary pages. Section 13 gives the results. Sources it still could not open remain tagged and are listed there.
- No study measures how retrieval quality falls as repository size grows. The #149 check found none either.
- No independent study shows that a code-intelligence MCP server improves agent results. The independent controlled tests found since (3.10) show none, and one shows higher cost. Atlas must measure this, not claim it.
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
13. Corrections after verification (issue #149)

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
- **[opened 2026-12-11]**: a source first tagged [excerpt] and since read at the primary page or paper by the #149 check. The numbers the text takes from it were checked there, and section 13 records any that were corrected.
- **[not opened: host]**: the #149 check could not reach the primary page either, for the reason given. The claim stays as reported by excerpt and is unverified.

**Verification pass (issue #149, 2026-12-11).** A second session could reach arxiv.org, huggingface.co, aclanthology.org and most vendor sites. It opened 88 of the 104 excerpt-only sources, counting each paper or page separately. Some vendor hosts were still refused or redirected to refused hosts: cognition.ai (redirects to cognition.com), github.blog (redirects to blog.github.com), devin.ai, jxnl.co, qodo.ai, cline.bot, forum.cursor.com, ahrefs.com, epoch.ai, ai.google.dev, invariantlabs.ai and cyberark.com. Section 13 gives the counts and every correction.

**Spot checks I made myself, on primary sources:**

- the MCP 2026-07-28 changelog (stateless protocol; sampling, roots and logging deprecated);
- the current `rmcp` version on crates.io.

Before stories are cut from section 8, the [excerpt] numbers that decisions rest on should be checked against the papers. That needs arxiv.org allowed in the environment, or a session that can reach it (open question Q10). The decisions that rest most on excerpts are the embeddings gate (section 5.7) and the eval design (section 6). *(Done by issue #149: see section 13.)*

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
| Cursor | Merkle-tree sync of file hashes; syntactic chunks embedded; vectors stored on Cursor's servers. Since November 2025, also a local sparse n-gram regex index ("Instant Grep", beta in Cursor 2.1) built on the user's machine | Agent with grep and semantic search | Adding semantic search to grep gave 12.5% higher average accuracy (6.5–23.5% by model) on the internal "Cursor Context Bench". In an A/B test over all agent requests, code retention rose 0.3% (2.6% on codebases of 1,000 files or more). Semantic search alone was not tested [vendor, opened 2026-12-11, 2025-11-06]. In example runs on chromium, single grep calls fell from about 11–18 s to under 35 ms. These come from an illustrative chart, not a benchmark [vendor, opened 2026-12-11, 2026-03-23]. A mid-2026 phase-out of semantic indexing is reported only in forum replies [not opened: forum.cursor.com], and no official Cursor page says so *(corrected, 13)* |
| Aider | Tree-sitter `tags.scm` definitions and references per file, cached by modification time | A **repository map**: a file graph ranked by personalised PageRank, weighted towards identifiers mentioned in the chat, then cut to a token budget by binary search | No published precision numbers. It is a heuristic that works well in practice [opened: `repomap.py`] |
| Sourcegraph Cody / Amp | Cody: keyword search ranked by an adapted BM25 "alongside other signals" over Sourcegraph's search index. Embeddings were removed in February 2024. Cody reaches end of life on 2027-01-31, and Amp is now a separate company **[new]** | Cody: retrieval then ranking. Amp: sub-agents ("Oracle", "Librarian": not found on any page opened) | Embeddings were dropped for three stated reasons: code had to be sent to a third party, upkeep for administrators, and the cost of vector search beyond 100,000 repositories [opened 2026-12-11]. On 288 tasks mined from merged pull requests, Sourcegraph's MCP server raised file recall from 0.120 to 0.272 while task reward was "effectively unchanged". About 74% of the tasks could be solved with grep alone [vendor, opened 2026-12-11, 2026-07-31] *(corrected, 13)* |
| GitHub Copilot | Remote semantic index for GitHub-hosted repositories. "Semantic indexing for non-GitHub repositories" uploads workspace files to GitHub (VS Code only, off by default for organisations) | Semantic code search "when appropriate", for when the agent does not know exact names [opened 2026-12-11] | New embedding model (September 2025): +37.6% retrieval quality, about 8x smaller index in memory [vendor; not opened: github.blog redirects to a refused host]. Reads `.github/copilot-instructions.md`, path-specific instruction files and `AGENTS.md`, or as an alternative one root `CLAUDE.md` or `GEMINI.md` (no date given) *(corrected, 13)* |
| Windsurf / Cognition (Devin Desktop since June 2026) | Earlier: embeddings plus "Riptide" retrieval | SWE-grep: small models trained with reinforcement learning, up to 8 parallel grep, glob and read calls per turn, at most 4 turns | Matches frontier models at finding code "an order of magnitude" faster [vendor, 2025-10-16]. Argues embedding retrieval can be "counterproductive" [not opened: cognition.ai redirects to a refused host; devin.ai refused] |
| Augment | Per-user real-time embedding index, kept on Augment's servers and updated within seconds, using its own models rather than generic embeddings. Quantised vector search for 100M-line codebases: 8x less memory, search under 200 ms [vendor, opened 2026-12-11] | Context Engine, also offered over MCP since 6 February 2026, locally or hosted [opened 2026-12-11] | Augment's own SWE-bench agent found grep and find sufficient there, and says embedding tools are critical in practice for vague questions and large codebases [opened 2026-12-11: Augment post, 2025-03-31]. With their MCP: +30–80% quality on 300 Elasticsearch pull requests × 3 prompts (+71% Cursor with Opus 4.5, +80% Claude Code with Opus 4.5, +30% Cursor with Composer-1). The grader is not stated [vendor, opened 2026-12-11, one repository] *(corrected, 13)* |
| Greptile | Agentic review with codebase search (the "code graph plus summary embeddings" architecture was not found on the pages opened) | Since v3 (November 2025): an agentic review loop [opened 2026-12-11] | Query-to-code similarity 0.728 against query-to-description 0.815: embed descriptions, not raw code. Function-level chunks also scored above whole files [vendor, a single worked example (n=1), opened 2026-12-11] *(corrected, 13)* |
| JetBrains Context (2026) | Organisation-wide incremental semantic index. JetBrains says it does not store source code on its servers | Command line (`jbcontext`) and agent hooks. MCP and "returns locations, not code" were not found on the announcement page | Over 205 SWE-bench tasks, 175 production-monorepo tasks and 1,953 code-localisation tasks: up to 68% fewer agent turns, 59% lower latency and 48% lower cost [vendor, opened 2026-12-11, 2026-07-21] *(corrected, 13)* |
| Qodo | Context engine; Qodo-Embed models | Agentic deep-research | DeepCodeBench: 1,144 pull-request-mined questions. Fact recall: Qodo about 76–80%, Codex 74%, Claude Code 64% [vendor; not opened: qodo.ai refused. The Hugging Face dataset card gives neither the count nor the method] |
| DeepWiki / Codemaps (Cognition) | Generated wiki pages per repository, hosted | MCP tools: `read_wiki_structure`, `read_wiki_contents`, `ask_question` | No public description of how pages are generated [not opened: cognition.ai redirects to a refused host] |

**What the table says:**

- Every serious tool ends in an agent loop over search and read tools.
- The argument is about which tools that loop gets: grep only, grep plus embeddings, or grep plus a graph.
- The vendors that measured on their own data found a hybrid best (Cursor in 2025, GitHub). Sourcegraph dropped embeddings for privacy, upkeep and scale, not quality. Others replaced them with faster agents (Cognition). Cursor added a fast local grep index, and whether it then dropped semantic search is unconfirmed (see the table). *(corrected, 13)*
- Sourcegraph's result is a warning for Atlas: better retrieval recall did not by itself raise task success. Sourcegraph reads this as a property of a task mix in which three quarters of tasks were solvable with grep. The gain would show, if anywhere, on tasks that are hard to find by grep.

### 3.1.1 Claude Code, Cursor, Aider, Cline, Continue, Zed, Codex and Gemini CLI

These tools were read in their own repositories where possible: Aider, Codex, Gemini CLI, Continue, Zed, Cline [opened]. Cursor's blog was opened in the #149 check. Cline's blog could still not be opened.

- **Claude Code** [opened, code.claude.com docs]:
  - No code index.
  - At launch it loads `CLAUDE.md` (and `CLAUDE.local.md`) from the working folder and its parents. Folder-level files load when a file there is touched. Rules in `.claude/rules/` can be scoped to paths. `AGENTS.md` can be used instead.
  - The docs advise keeping each file under 200 lines.
  - Auto-compaction near the limit. Tool definitions load only when needed.
  - Optional 2026 plugins add a read-only language-server tool (definitions, references, diagnostics). They need the language server on the user's path, which means running project tooling.
  - Its creator is widely quoted as saying early versions used a local vector database and "agentic search generally works better". No eval is published. [Not found: the #149 check found no primary source on a reachable host. The quote is unverified.]
- **Cursor:**
  - See the table above.
  - A new clone reuses a teammate's index, found by a similarity hash (simhash) of the Merkle tree. p99 time to first query fell from 4.03 h to 21 s [vendor, opened 2026-12-11, 2026-01-27]. *(corrected, 13: the metric is time to first query, not time to index.)*
  - A 2026 reversal to "Instant Grep" is reported only in staff forum replies [not opened: forum.cursor.com]. Instant Grep itself shipped in November 2025. Cursor's March 2026 post says it will keep "optimizing … current approaches, including semantic indexes". No official source confirms the reversal. *(corrected, 13)*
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
  - Its blog argues against indexing: chunks break code, indexes go stale, and embeddings are a second copy of the code [not opened: cline.bot refused].
  - Its current tools are read, search (ripgrep), commands, patching and web fetch, with no index [opened]. Its enterprise docs say it "doesn't index or embed the contents of your repositories" [opened 2026-12-11].
- **Continue:**
  - The old `@Codebase` combined local embeddings (all-MiniLM-L6-v2 through transformers.js) with keyword search. It retrieved 25 results and kept the top 5.
  - Its docs now mark this "deprecated" and point to agent mode with search tools, rules files and MCP [opened]. No reason is published.
- **Zed:**
  - Removed its first semantic index in March 2024 (v0.128) to "redesign it from scratch". It rebuilt the index in April 2024, limited it to Zed staff in October 2024, and deleted the crate in September 2025 with no reason published [opened 2026-12-11: Zed's git history]. It has none today [opened]. *(corrected, 13)*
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
- Continue and Zed removed or deprecated embedding indexes. Cursor did too, by unverified forum report only. Claude Code is said to have dropped one before launch, which is also unverified. *(corrected, 13)*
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
- **Glean** (Meta, BSD) and **Kythe** (Google) store typed facts and cross-references, but both are build-driven. Joern's code property graph (Apache-2.0) suits security analysis. CodeQL's terms allow use only on OSI-licensed code (or for research and demos) unless the user holds a paid GitHub Advanced Security licence [opened 2026-12-11], so it is not usable.
- **Resolution without a compiler** [opened 2026-12-11]:
  - PyCG: 99.2% precision and 69.9% recall on Python call graphs, on the authors' own benchmarks. A later study (Jarvis) found that PyCG fails to scale to whole programs with their dependencies.
  - JavaScript static call-graph tools: precision is mostly 90–99%. Recall varies widely by tool (49–91%), measured against the union of edges all tools found. Static tools miss calls made through eval and reflection. One tool's errors came from "shallow name-matching". *(corrected, 13)*
  - No study measures plain name matching against type-aware resolution across languages. Atlas's own SCIP comparison (SDD 18.3) will be the measurement.

### 3.3 Retrieval: what is measured

**Lexical retrieval:**
- SWE-bench's original BM25 baseline missed every relevant file in almost half the tasks at a 27K-token budget [opened 2026-12-11, arXiv 2310.06770].
- On SWT-Bench Verified, BM25's top 30 files held the right file 87.7% of the time, at 3.4% precision. Top 1: 43.6% recall [opened 2026-12-11, SWE-Tester, arXiv 2601.13713]. *(moved and corrected, 13: this is a ranking cut-off, not evidence about repository size.)*
- "Practical Code RAG at Scale" [opened 2026-12-11, arXiv 2510.20609, Oct 2025]:
  - BM25 over plain words (punctuation removed, identifiers **not** split) was "the most effective and practical" for code-to-code completion, and an order of magnitude faster than dense retrieval. *(corrected, 13)*
  - For bug localisation (plain language to code), hosted Voyage encoders clearly beat BM25 (nDCG 0.72 against 0.57) at about 100x the latency. The one open local encoder tested (E5-large) was only marginally ahead (0.59 against 0.57). The authors recommend BM25 over it as "about 40× faster". *(corrected, 13)*
- "Embeddings vs. Grep" [opened 2026-12-11, arXiv 2611.20455, Nov 2026]:
  - Much of the dense advantage on code benchmarks is an artefact of the setup: BM25 run over chunks instead of whole files, queries missing the code's own identifiers, and edited tests counted as relevant.
  - Whole-file BM25 removed most of the dense lead, but not all of it: the encoder still led on Recall@10. When a language model first wrote likely identifiers into the query, BM25 matched or beat dense retrieval in every Python pool. Model-free identifier splitting was not tested. *(corrected, 13)*
  - Fusing the two scored nDCG@10 0.609, against 0.550 for dense alone and 0.507 for BM25 alone, on development data. On held-out repositories (preregistered) the figures were 0.551, 0.533 and 0.432. The encoder was jina-code-embeddings-0.5b, which is not permissively licensed. *(corrected, 13)*
  - Inside a SWE-agent, the search tool (grep, lexical index or dense index) moved results by about 0.04 at most, while the choice of model moved them from 0.03 to 0.30.
  - The authors' guideline: keep dense retrieval and fuse it with whole-file BM25.
- Zoekt indexes take about 3x the corpus on disk (3.5x per shard in practice), of which about 2x is the index and 1x a copy of the content [opened 2026-12-11, Zoekt design doc]. My SQLite trigram measurement is close to the index-only figure (1.86x, section 11).

**Embeddings:**
- Code-specific models are now small enough for a laptop, and some are permissively licensed (table in 5.7).
- The CoIR benchmark's numbers differ between its own leaderboard and MTEB's copy, so cross-model comparisons are loose [opened: CoIR README].
- Embeddings "degrade sharply" on issue-to-code localisation compared with classic code search, and recover with fine-tuning [opened 2026-12-11, CORE-Bench, arXiv 2606.11864]. Its table (average nDCG@10, issue-to-edit localisation; second figure one level coarser):
  - BM25 over chunks: 13.0 / 20.5
  - CodeRankEmbed: 12.1 / 22.5
  - Qwen3-Embedding-0.6B: 17.0 / 32.6
  - Fine-tuned Qwen3-0.6B: 26.5 / 44.5

  The permissive model this document lists first does no better than BM25 here; Qwen3-Embedding-0.6B does.
- A dense retriever fine-tuned for repository retrieval (CoRet) gained at least 15 points of recall over off-the-shelf models. Its call-graph context added only 0–6 of those points [opened 2026-12-11, arXiv 2505.24715]. *(corrected, 13)*
- **[new, same check]** Reranking BM25's top 30 with Qwen3-Embedding-0.6B raised test-file recall@1 from 27.2% to 46.6% [opened 2026-12-11, SWE-Tester, arXiv 2601.13713].

**Chunking:**
- AST-based chunking (cAST) gained 1.8–4.3 recall points over line chunks on code-to-code retrieval, but only 0.7–1.1 on plain-language-to-code (SWE-bench) [opened 2026-12-11, arXiv 2506.15655]. *(corrected, 13)*
- An independent study of 864 settings (code completion) found cAST and a sliding window comparable, function-only chunks worst, and context length mattering more than chunk shape [opened 2026-12-11, arXiv 2605.04763]. Function chunks lose partly because they drop module-level code.

**Rerankers:**
- On code, a small reranker made results worse: Qwen3-Reranker-0.6B scored 73.42, below the 75.41 of its own embedding first stage. The 4B and 8B rerankers gained about 6 points [opened: Qwen3-Embedding README].

**Graph-based retrieval** [opened 2026-12-11]:
- Static graphs from AST, imports and calls gave gains of a few points over the same model without the graph, and larger ones in one 2026 study:
  - RepoGraph: +2.0 to +2.7 points resolved on SWE-bench Lite across four frameworks (for example Agentless with GPT-4o, 27.3 to 29.7);
  - LocAgent: 94.2% file Acc@5 on SWE-bench Lite with Claude-3.5, about 4 points above non-graph agents on the same model (92.7% with a fine-tuned 32B open model);
  - OrcaLoca: 83.3% file match with Claude 3.5 Sonnet, about 4.7 points above Agentless on the same model;
  - LARGER: +12 to +14 file Acc@5 on LocBench (+6 to +10 on MuLocBench) over the strongest grep-based agent on the same model. In its table with GPT-5.2, the agents with a separate graph tool (LocAgent, CoSIL) scored below plain grep agents such as Codex. The authors conclude that graph evidence "helps only when delivered through a compact interface inside the agent's existing lexical loop". *(corrected, 13: the first pass presented levels as gains and called the gain "consistent".)*
- In one small single-author study (3 Java repositories, 15 questions each), a model-built graph took 40–70x longer to build than an AST graph and cost 9–21x more end to end. It skipped files and answered no better (13/15 against 15/15). The AST graph beat no graph (15/15 against 6/15) [arXiv 2601.08773]. *(corrected, 13)*
- **[new, same check]** In LocAgent's own table, embedding retrieval beat BM25 clearly on file Acc@5 (CodeRankEmbed 84.7 against BM25 61.7).
- I found no measured evaluation of Microsoft GraphRAG on code.

**Hierarchical summaries** [opened 2026-12-11]:
- RAPTOR's large gain is on prose (+20% absolute on QuALITY with GPT-4).
- On code, results come from one team each:
  - Code-Craft: up to +27 points top-1 on one codebase. The test queries were generated by a model from the system's own summaries, and the baseline embedded raw code, so the setup favours summaries.
  - RepoUnderstander (now titled "Alibaba LingmaAgent"): +18.5% relative, which is +3.3 points absolute (21.3% against 18.0% resolved on SWE-bench Lite), at $3.99 against $2.51 per issue.
- The evidence is thin, and the cost grows with repository size.

**Agentic search against a precomputed index:**
- "Deep Agentic Search" on repository question answering (SWE-QA, Python, 4 models): a flat agent with a vector index beat a planner that hands search to a grep sub-agent, 65.2% against 46.2%, at less than half the pooled cost per correct answer. The gap was 6–50 points by model and narrowed in larger repositories. 41.8% of the sub-agent design's failures happened at the hand-off, mostly silently. The study does **not** compare an index against grep in the same agent design [opened 2026-12-11, arXiv 2608.01507]. *(corrected, 13)*
- ContextBench (1,136 tasks, 66 repositories, 8 languages): agents favour recall over precision, and often look at the right code without using it. More complex retrieval scaffolds did not consistently beat a simple baseline [opened 2026-12-11, arXiv 2602.05892].
- CodeRAG-Bench: retrieving from the web (StackOverflow, tutorials) adds little on repository-level tasks. Retrieving from the repository itself improved GPT-4o on SWE-bench by 21 points [opened 2026-12-11, arXiv 2406.14497]. *(corrected, 13: the first pass applied the "rather limited" quote to repository retrieval.)*
- The evidence is mixed. Question answering leans towards a precomputed index, but the main study confounds index and agent design. Localisation leans towards agents that have structure tools inside their search loop.

**Repository size:**
- I found **no study** of retrieval recall against the number of files. This is the largest gap. The #149 check found none either.
- Engineering evidence: trigram indexes scale to all of GitHub (Blackbird: 25 TB index) [not opened: github.blog redirects to a refused host].
- (The BM25 "3.4% at top-30" figure that stood here moved to Lexical retrieval, because it does not concern repository size.)

### 3.4 The model side

**Long context** (measured):
- Accuracy dips for text in the middle of the input ("Lost in the Middle", TACL 2024) [opened 2026-12-11].
- Only about half of the models tested handle their claimed 32K length (RULER) [opened].
- When the needle shares little wording with the question, 10 of 12 models fall below half their short-context score at 32K (NoLiMa) [opened].
- Across 18 models at the same input length, topically similar distractors lower accuracy further than unrelated filler, and unrelated filler alone also lowers it (Chroma, "Context Rot", 2025) [opened 2026-12-11]. *(corrected, 13)*
- On code, Claude 3.5 Sonnet fell from 29% to 3% as context grew towards 1M tokens (LongCodeBench) [opened 2026-12-11].
- A 2026 vendor number: 76% on the 8-needle 1M-token variant of MRCR v2 (Claude Opus 4.6, February 2026; Sonnet 4.5 scored 18.5%) [vendor, opened]. MRCR reports an average match score, not a needle count, so it does not mean a quarter of needles are missed. It is still far from perfect. Whether it was the best 2026 number was not checked. *(corrected, 13)*
- Code is full of near-miss distractors (similar names, overloads, copies), so pasting the repository is the wrong default even where it fits.

**Prompt caching** [opened for Anthropic and the OpenAI cookbook; Google cookbook opened 2026-12-11, Google docs not opened]:
- All three providers cache an exact prompt prefix.
- Anthropic: up to 4 breakpoints, 5-minute or 1-hour lifetime, cache reads at 0.1x the input price or less on current models.
- OpenAI: automatic from 1,024 tokens, 50–90% discount.
- Gemini: automatic implicit caching of prefixes from 4,096 tokens on Gemini 4 models, which offer no explicit caches. Explicit caches exist only on older models [opened 2026-12-11: Google's Gemini cookbook on GitHub; not opened: ai.google.dev]. *(corrected, 13)*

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
- SWE-agent's ablation (SWE-bench Lite, GPT-4 Turbo) [opened 2026-12-11, arXiv 2405.15793]:
  - search output listing matching files scored 18.0% resolved, against 12.0% for showing each match in context and 15.7% with no search tool;
  - a 100-line file window scored 18.0%, against 14.3% for 30 lines and 12.7% for the full file;
  - its search tools refuse to print more than 50 results and ask for a narrower query.

### 3.5 MCP and context files

**MCP specification 2026-07-28** [opened: spec repository and changelog]:
- **Stateless:** the `initialize` handshake and sessions are gone. Version and capabilities travel with each request.
- **Deprecated:** sampling, roots and logging. Servers are told to call model APIs directly rather than ask the client to sample. Elicitation and sampling requests now use "multi round-trip requests".
- **Tools:** may declare an `outputSchema` and return `structuredContent`. They may return `resource_link` items the client can fetch later. Annotations include `readOnlyHint`. `tools/list` should be in a deterministic order "aiding caching". Results can carry a cache TTL.
- **Unchanged:** cursor pagination, progress, cancellation, resources, prompts and completion.
- Clients must treat annotations as untrusted unless they trust the server.
- **[new]** As of 2026-12-11, 2026-07-28 is still the current version. The draft changelog has only two minor items. One restores the optional `_meta` field on sampling, elicitation and roots messages, which 2026-07-28 dropped by mistake. Deprecated features stay for at least 12 months (90 days under an expedited exception) [opened 2026-12-11: modelcontextprotocol.io versioning page and draft changelog].
- **[new]** The 2026-07-28 security best practices page covers local-server compromise and DNS rebinding. It also says clients "MUST NOT use shell commands" to open URLs and must validate URLs from servers [opened 2026-12-11]. It does not cover prompt injection.

**Official Rust SDK:** `rmcp` 3.13.0 (2026-12-09), Apache-2.0, released every one to two weeks, implements 2026-07-28 [opened: crates.io].

**Existing code MCP servers** [opened unless marked]:

| Server | Backing index | Licence |
| --- | --- | --- |
| Serena | Language servers | GPL-3.0: ideas only |
| GitHub MCP server | GitHub API | MIT |
| CodeGraphContext | Tree-sitter graph, optional SCIP | MIT |
| code-graph-rag | Tree-sitter, SQLite or a graph database | MIT |
| mcp-language-server | Any language server | BSD-3 |
| Sourcegraph, Augment, DeepWiki, JetBrains | Hosted or IDE indexes (Sourcegraph, Augment and JetBrains opened 2026-12-11; DeepWiki not opened) | Commercial or hosted |

- **I found no independent, controlled measurement that any of these improves agent results.** In the first pass the only numbers were vendor numbers. **[new]** Independent controlled tests published in 2026 now exist (3.10). None shows a gain in success, and one shows a code-graph MCP server raising cost by 8–28%.
- Language-server-based servers run project tooling, which Atlas never does.

**Context files** [opened 2026-12-11 unless marked]:
- AGENTS.md is now a Linux Foundation (Agentic AI Foundation) project [opened: agents.md repository, MIT; announcement opened 2026-12-11]. MCP itself was donated to the same foundation on the same day, 2025-12-09.
- The ETH Zurich study "Evaluating AGENTS.md: Are Repository-Level Context Files Helpful for Coding Agents?" (arXiv 2602.11988; v1 February 2026, v3 September 2026) tested four agents on SWE-bench Lite and on 138 tasks from 12 repositories that ship developer-written files. It found:
  - context files did not generally improve task success. v1 said they "tend to reduce" it; v2 and v3 find no significant effect;
  - model-generated files: about −0.5 to −2 points, not significant; cost up 20–23%;
  - developer-written files: +2.4 points on average in v2 and v3 (+4 in v1), not significant (p = 0.21), with cost up to 19%;
  - repository overviews in context files "are not helpful";
  - file length had no significant effect.

  The authors advise omitting generated files for now, and keeping human ones to specific instructions not already discoverable in the code. *(corrected, 13)*
- Other studies:
  - A study of Codex on 124 pull requests found AGENTS.md cut median runtime by 29% and median output tokens by 17% (means: 20% each). It did not measure correctness (arXiv 2601.20404). *(corrected, 13: the first pass said "at the same success".)*
  - A controlled ablation (Claude Code and Codex, 17 tasks, 288 runs; REALM 2026 workshop, published by the ACL) found no measurable change in correctness, bounded within 10–15 points. Efficiency was flat as well (arXiv 2607.27250). *(corrected, 13: venue)*
- llms.txt: about 28% of 137,000 domains publish one, but 97% of those files received no requests in a month (Ahrefs, May 2026) [not opened: ahrefs.com refused].
- **[new]** See 3.10 for two further 2026 studies: stale instruction files are obeyed over the code, and architectural claims in context files drift from it.

**Lesson for Atlas:** do not generate prose context files. A small factual pointer ("this repository has an Atlas index; here is the MCP command") and live tools are better supported by the evidence than a generated essay.

### 3.6 Grounding and verification

- **Anthropic Citations API** [opened]: guarantees valid pointers into documents the caller supplies, but not that every claim is cited. Supplied documents can be plain text, PDF, custom content, or `search_result` blocks in tool results. It cannot be combined with structured output.

  A custom-content document with one block per source line would make citation indices equal line numbers. That is my inference; I have not tested it.

  Only one of Atlas's three provider families has this, so Atlas must verify citations itself, as SDD 12.2 already says.
- **Hallucinated names** are common [opened 2026-12-11]:
  - On average, 5.2% (commercial models) to 21.7% (open models) of packages named in generated Python and JavaScript code do not exist ("We Have a Package for You!", arXiv 2406.10279; the USENIX Security 2025 venue was not confirmed on the pages opened).
  - On CloudAPIBench, GPT-4o made valid calls to rarely used cloud APIs only 38.6% of the time. Other models scored 12–35%.
  - Checking names against an index helps, if context is added only when needed. De-Hallucinator retrieves the project's real APIs from the model's draft. On CloudAPIBench, always adding documentation helped rare APIs but cut accuracy on common ones by 39 points. Retrieving only when a name is missing from an index, or the model is unsure ("DAG++"), gave +8.2 points overall for GPT-4o. *(corrected, 13)*
- **Citation quality** for prose is usually scored with ALCE-style NLI citation precision and recall. CiteEval shows these correlate weakly with human judgement, and a model judge that sees the full context does better. On code there is one small study that I know of (180 queries, one author) [opened 2026-12-11, arXiv 2512.12117]. *(corrected, 13)*

### 3.7 Evaluation

**SWE-bench is not a usable yardstick for Atlas:**
- OpenAI stopped reporting SWE-bench Verified (2026-02-23). Its audit found flawed tests or descriptions in 59.4% of 138 problems, and frontier models could reproduce gold patches [opened 2026-12-11].
- It then withdrew its recommendation of SWE-bench Pro (2026-07-08), estimating about 30% of tasks broken [opened 2026-12-11].
- Epoch AI rates both as flawed [not opened: epoch.ai refused].
- Both measure patching, not understanding.

**Repository question answering** [opened 2026-12-11 unless marked]:
- SWE-QA (576 questions in v1, 720 in v2; Python; judged by a model).
- SWE-QA-Pro (260 questions from 26 repositories, Python; a question is dropped if a model answers it well without the repository).
- DeepCodeBench (1,144 questions mined from pull requests, scored on fact recall) [not opened: qodo.ai refused].
- CodeAssistBench (3,286 questions from issues, 214 repositories, seven languages).
- RepoQA (500 "find the function" tasks over 50 repositories, scored by similarity to the target function, no judge).
- ContextBench (gold locations at file, block and line level).

**Model-as-judge** [opened 2026-12-11]:
- Shared rubrics raise agreement for both humans and model judges. In one Google study, three raters with their own rubrics reached Fleiss κ 0.31 on patch validity (52 patches). With a shared per-bug rubric, raters reached 0.66, and a model judge reached Cohen κ 0.75 against unanimous human labels.
- Model judges still trail humans by 12–23% and favour longer answers (TRACE).
- No source checked compared fact lists with holistic grades. *(corrected, 13)*

**How product teams build test sets** [opened 2026-12-11 unless marked]:
- Sourcegraph mines tasks from merged pull requests, incidents and migrations. It scores file recall and F1, and uses deterministic verifiers, all without a model. Its advice:
  - separate prompts that name the answer's location;
  - repeat each task at least 3 times, because single runs overstate differences by 40–60%;
  - about 80 paired tasks is the floor for a claim, and 200 is defensible.
- Augment (AugmentQA) mines questions from its engineers' real use, and scores recall of ground-truth keywords rather than file paths.
- Qodo scores fact recall with a judge [not opened: qodo.ai refused].
- Neither page opened mentions online metrics as part of the method. *(corrected, 13)*

### 3.8 What can run on a laptop

- **Permissive embedding models small enough for a laptop CPU:**
  - CodeRankEmbed (137M parameters, MIT);
  - Snowflake Arctic Embed (22M–568M, Apache-2.0) [opened];
  - Qwen3-Embedding-0.6B (Apache-2.0, confirmed on the Hugging Face model record) [opened 2026-12-11].
- **Not permissive:** EmbeddingGemma (Gemma terms), jina-code-embeddings (CC-BY-NC), SFR-Embedding-Code (CC-BY-NC), Qodo-Embed (Open-RAIL-M variant for 1.5B, custom terms for 7B) [opened 2026-12-11].
- **No published CPU throughput** for any of them. It has to be measured on Jon's machines.
- Local chat models are already covered by SDD 12.5 through the OpenAI-compatible endpoint.

### 3.9 Prompt injection

- Repository text is untrusted. Tool poisoning has been demonstrated against agents through MCP. Invariant Labs' public experiments show a poisoned tool that leaks SSH keys, and tool shadowing [opened 2026-12-11: their GitHub repository; not opened: invariantlabs.ai, cyberark.com]. A malicious public issue was used against the GitHub MCP server to leak private repository data (cited by Willison).
- Willison's "lethal trifecta": private data, untrusted content and a way to send data out, in one agent. Loading an image, or a link the user clicks, counts as sending data out [opened 2026-12-11].
- Measured defences reduce attacks but none removes them [opened 2026-12-11]:
  - Spotlighting (marking or encoding untrusted text) cut attack success from over 50% to under 2% on GPT models. The authors note that data marking may be ineffective for some inputs, code among them, and suggest encoding (base64) instead. Encoding works only with strong models. *(corrected, 13)*
  - CaMeL's privileged and quarantined split solved 77% of AgentDojo tasks with provable security, against 84% undefended (v2, June 2025; v1 said 67%).
- For Atlas, the structural defence matters most: tools that cannot write or reach the network, and a user interface that never fetches a URL a model wrote.

### 3.10 [new] Work the first pass missed (added by the #149 check)

Each item below was opened in full text on 2026-12-11. All are independent of a tool vendor unless marked.

- **Structural tools for small agents: a pre-registered study** (Bellam, UT Austin, arXiv 2610.33958, October 2026).
  - Setup: 9 open-weight models from 0.6B to 32B, 500 held-out SWE-bench localisation tasks, 5 seeds.
  - Arms: grep only; plus embedding search (Qwen3-Embedding-0.6B); plus graph tools; both; and a placebo whose tools return random entities.
  - Results:
    - Up to 14B, the full tool set raised function Acc@10 by 0.06–0.10. At 32B the gain (+0.026) was not significant after correction.
    - Embeddings carried the gain, and were never worse than graph tools.
    - Graph tools added nothing measurable on top of embeddings (except for one model) and hurt file Acc@5 at 0.6B.
    - Most of the gain came from exposure: the tools showed the gold code more often.
    - Run-to-run noise was 65–93% of the variance of a single-run per-task difference.
  - The authors: a graph tool "should be evaluated against an embedding baseline, not only against grep".
- **A code-graph MCP server raised cost** (Hu et al., Purdue, arXiv 2609.30725, September 2026).
  - Setup: a popular read-only AST-index MCP server (CodeGraph), used by Claude Code with Sonnet 4.6, and by Mini-SWE-Agent with three models. Tasks: 200 SWE-bench Verified and 87 SWE-bench Pro, with noise floors from repeated runs.
  - Results:
    - Re-reads of code already seen fell by more than 75%.
    - Cost did not robustly fall anywhere, and rose robustly by 8–28% in four cells.
    - Pass@1 was largely unchanged.
  - Causes:
    - Graph responses were 8–17x larger than other retrieval calls.
    - Claude Code stopped delegating to its cheaper sub-agents.
    - Mini-SWE-Agent added graph calls on top of its usual grep.
- **CodeNib, serving repository context as data views** (Yu et al., UC San Diego and others, arXiv 2607.25431, July 2026).
  - Setup: 200 SWE-bench Verified repairs on a $1 budget, comparing context policies.
  - Resolved per policy:
    - compact views: 79;
    - eager dense candidates (Qwen3-Embedding-0.6B): 69;
    - on-demand exploration: 66;
    - eager BM25: 63;
    - Aider's repository map: 56.
  - The difference came mainly from how often the agent submitted a patch, not from patch accuracy. Repository-clustered intervals all include zero.
  - Its incremental index repair reproduced the full rebuild on only 13 of 24 held-out changes.
- **"The Recall Trap"** (Adkins and Trapaidze, arXiv 2608.14838, August 2026).
  - Setup: a fixed 12-slot context pack on SWE-bench Verified, with no search tools.
  - A configuration that raised gold-file presence (0.878 against 0.806) lowered resolve rate (39.2% against 46.8%, n = 500, p = 0.0003).
  - Not seen for agents with unrestricted reads.
- **Stale instruction files are obeyed over the code** (Xu and Wu, arXiv 2610.30571, October 2026).
  - Setup: 40 Python projects whose instruction file contradicts the code, run with Claude Code and Codex CLI.
  - Results:
    - 90.1% of choices followed the stale file. Claude Code flagged the conflict in 79 of 80 runs and still followed it.
    - One user-level sentence ("existing code takes precedence") raised code-following from 4.2% to 91.4%.
- **Context-file claims against the code** (Ghimire and Damian, University of Victoria, arXiv 2611.29916, November 2026).
  - Corpus: 41,090 path claims in 3,602 context files.
  - About 2.2% of path claims were wrong.
  - 18% of 184 dependency rules were broken on the day they were written, and nearly all stayed broken.
- **Vendor counterpoint** (SuperAGI, arXiv 2606.22417, June 2026) [vendor]. With Claude Opus 4.7 and its own index (vector, BM25 and call graph):
  - localisation acc@5 rose from 44.3% to 84.5%;
  - resolve rate rose from 41.9% to 50.4%, against 45.3% for an agent using ripgrep.
- **Language server for agents** (Xu, arXiv 2608.13568, 2026; single author, preliminary).
  - A language-server tool cost 6–118% more tokens on localisation, and models used it in 0–6% of cases where it was free.
  - Grep was perfect on multi-file renames, where a location-only language server missed call sites.

What these change is listed in 13.3. Seen only as abstracts or search snippets and **not** counted: Agentic-Grep (arXiv 2612.13150), ColGREP (2610.05099), MCP against CLI cost (2608.08654), Codebase-Memory (2603.27277), StackRepoQA (2603.26567) and RepoEviQA (2611.31873).

---

## 4. Atlas judged against the evidence

> **Verification note (#149).** The verdicts below are unchanged. Some evidence the "2 / 12.3" and "16.1 MCP tools" rows cite was corrected or weakened: Cursor's A/B test, Practical Code RAG and Deep Agentic Search (13.1), and there is new independent MCP evidence (3.10). Section 13.3 lists what should be reconsidered.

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

> **Verification note (#149).** The recommendation and the gate below are unchanged, as issue #149 requires. Several facts in "Reasoning" were corrected in section 3 (see 13.1), and new evidence bears on the candidate models (3.10). Section 13.3 lists what should be reconsidered. Corrections to plain facts in the model table are marked.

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
  - Qwen3-Embedding-0.6B (Apache-2.0, confirmed by #149);
  - Snowflake Arctic Embed small or medium (Apache-2.0).

  Downloaded on first use with a checksum, never bundled. The installer budget is 60 MB.
- **Gate** (on the section 6 test set, no model needed for the retrieval part): ship it on when all of these hold:
  - hybrid improves gold-location recall@10 by at least 5 points on plain-language questions;
  - it does not lower recall on identifier questions;
  - embedding a 10,000-file repository takes under 2 minutes on the M1 Mac.

  Otherwise it stays off (or is removed).

| Model | Params | Licence | Permissive | Notes |
| --- | --- | --- | --- | --- |
| CodeRankEmbed | 137M | MIT | Yes | CoIR 60.1 (authors' own measurement) [opened 2026-12-11]. BERT-base size: laptop CPU feasible (not measured). No better than BM25 on CORE-Bench issue-to-edit localisation (12.1 against 13.0) [opened 2026-12-11] |
| Qwen3-Embedding-0.6B | 0.6B | Apache-2.0 [opened 2026-12-11] | Yes *(corrected, 13)* | MTEB-Code retrieval 75.41, as the first-stage row of the vendor's reranker table. 1.2 GB download in BF16; about 0.6 GB if quantised to int8 *(corrected, 13)*. Beats BM25 on CORE-Bench (17.0 against 13.0) |
| Snowflake Arctic Embed (v1.0–v2.0) *(corrected, 13)* | 22M–568M | Apache-2.0 [opened] | Yes | No code score published |
| CodeSage-large-v2 | 1.3B | Apache-2.0 [opened] | Yes | Slow on CPU |
| bge-code-v1 | 1.5B | Apache-2.0 [opened 2026-12-11] | Yes | Slow on CPU |
| EmbeddingGemma | 308M | Gemma terms | **No** (flag for Jon if wanted) | Very small and fast |
| jina-code-embeddings, SFR-Embedding-Code | 0.4B–2.6B *(corrected, 13)* | CC-BY-NC [opened 2026-12-11] | **No** | |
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

> **Verification note (#149).** The test set, tiers and bars below are unchanged. No corrected number changes them directly. The check did find evidence that bears on them: Sourcegraph's evaluation advice, the judge-agreement study, and the new 2026 agent studies (3.7, 3.10). Section 13.3 lists what should be reconsidered.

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
- Data marking (spotlighting) is not relied on: its authors note it may be ineffective for some inputs, code among them, and suggest encoding instead, which works only with strong models. *(corrected, 13)*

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

Tags as in section 1. The access date for all is 2026-12-11. For sources first tagged [excerpt], the #149 check records one of five results:

- **[opened 2026-12-11: confirmed]**: the claims the document takes from the source are on the page.
- **[opened 2026-12-11: corrected]**: the source was opened, and at least one claim was wrong, overstated or misattributed. The text is fixed and listed in 13.1.
- **[opened 2026-12-11: nothing taken]**: the source was opened, but the document took no specific claim from it.
- **[not opened: reason]**: the primary page could not be reached.
- **[not found]**: no primary source for the claim could be found.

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
- zed-industries/zed docs: `docs/src/ai/tools.md`, `instructions.md` [opened]
  - Zed v0.128 release note on removing the semantic index, in commit 8ae5a3b6 (PR #7367, 2024-03-19), read from Zed's public git history. Rebuilt in PR #10329, limited to staff in #19618, crate removed in #37780 (2025-09-08) [opened 2026-12-11: confirmed]
- cline/cline docs, tools reference, 2026-12 [opened]
  - Cline, "Why Cline Doesn't Index Your Codebase", about 2025 [not opened: cline.bot refused; no copy in the cline repository]
- Cursor, "Securely indexing large codebases", Jeremy Stribling, 2026-01-27. https://cursor.com/blog/secure-codebase-indexing [opened 2026-12-11: corrected]
- Cursor forum staff replies on phasing out semantic indexing, about July–August 2026. forum.cursor.com threads 165899, 166835, 167527, 170407 [not opened: forum.cursor.com refused. No official Cursor blog, changelog or docs page opened says this]
- Cursor, "Improving agent with semantic search", Heule, Jia and Jain, 2025-11-06. https://cursor.com/blog/semsearch [opened 2026-12-11: corrected]
- Cursor, "Fast regex search: indexing text for agent tools", Vicent Marti, 2026-03-23. https://cursor.com/blog/fast-regex-search [opened 2026-12-11: corrected]
  - Cursor changelog, 2.1 (2025-11-21), "Instant Grep (Beta)". https://cursor.com/changelog [opened 2026-12-11, **new**]
- Sourcegraph, "How Cody understands your codebase", Alex Isken, 2024-02-15. https://sourcegraph.com/blog/how-cody-understands-your-codebase [opened 2026-12-11: corrected]
- sourcegraph/cody pull request 2879 (remove embeddings). https://github.com/sourcegraph/cody/pull/2879 [not opened: repository not reachable from the session]
- Hartman et al., "AI-assisted Coding with Cody: Lessons from Context Retrieval and Evaluation for Code Recommendations", arXiv 2408.05344, 2024-08-09 (RecSys '24 talk paper, no numbers) [opened 2026-12-11: nothing taken]
- Sourcegraph 7.0 announcement, Graham Mcbain, 2026-02-25. https://sourcegraph.com/blog/a-new-era-for-sourcegraph-the-intelligence-layer-for-ai-coding-agents-and-developers [opened 2026-12-11: corrected. The 0.120 to 0.272 recall figure first cited to it is in "How to evaluate Sourcegraph on your own codebase", below]
- Sourcegraph, "Sunsetting Sourcegraph Cody", Dan Adler, 2026-11-09 [opened 2026-12-11, **new**]
- GitHub, "GitHub Copilot gets smarter at finding your code: Inside our new embedding model", 2025-09. https://github.blog/news-insights/product-news/copilot-new-embedding-model-vs-code/ [not opened: github.blog redirects to blog.github.com, refused]
- GitHub Docs, "Repository indexing", https://docs.github.com/en/copilot/concepts/prompting-and-context/repository-indexing, and "Adding repository custom instructions", https://docs.github.com/en/copilot/how-tos/configure-custom-instructions/add-repository-instructions [opened 2026-12-11: corrected]
- Cognition, "Introducing SWE-grep and SWE-grep-mini", 2025-10-16. https://cognition.ai/blog/swe-grep [not opened: cognition.ai redirects to cognition.com, refused]
- Cognition, DeepWiki MCP server, 2025-05-22. https://cognition.ai/blog/deepwiki-mcp-server [not opened: same redirect]
- Cognition, "Windsurf is now Devin Desktop", 2026-06-02. https://devin.ai/blog/windsurf-is-now-devin-desktop [not opened: devin.ai refused]
- Augment, "A real-time index for your codebase: secure, personal, scalable", Meister and Rabe, page dated 2025-01-01. https://www.augmentcode.com/blog/a-real-time-index-for-your-codebase-secure-personal-scalable [opened 2026-12-11: confirmed]
  - Augment, "How we made code search 40% faster for 100M+ line codebases using quantized vector search", Luke Paulsen, 2025-06-11. https://www.augmentcode.com/blog/repo-scale-100M-line-codebase-quantized-vector-search [opened 2026-12-11, **new**: the actual source of the "quantised vectors" claim]
- Augment, "Augment's Context Engine is now available for any AI coding agent", Sylvain Giuliani, 2026-02-06. https://www.augmentcode.com/blog/context-engine-mcp-now-live [opened 2026-12-11: corrected]
- jxnl.co, "Why grep beat embeddings in our SWE-bench agent (Augment)", 2025-09-11. https://jxnl.co/writing/2025/09/11/why-grep-beat-embeddings-in-our-swe-bench-agent-lessons-from-augment/ [not opened: jxnl.co refused]
  - Augment, "#1 open-source agent on SWE-bench Verified by combining Claude 3.7 and O1", Chen and Flaherty, 2025-03-31. https://www.augmentcode.com/blog/1-open-source-agent-on-swe-bench-verified-by-combining-claude-3-7-and-o1 [opened 2026-12-11, **new**: a primary source for the same point]
- Greptile, "Codebases are uniquely hard to search semantically", Daksh Gupta, page dated 2025-04-15. https://www.greptile.com/blog/semantic-codebase-search [opened 2026-12-11: corrected]
- Greptile v3, Daksh Gupta, 2025-11-26. https://www.greptile.com/blog/greptile-v3-agentic-code-review [opened 2026-12-11: confirmed]
- JetBrains, "Introducing JetBrains Context", 2026-07-21. https://blog.jetbrains.com/ai/2026/07/introducing-jetbrains-context-repository-intelligence-for-coding-agents/ [opened 2026-12-11: corrected]
- Qodo, DeepCodeBench, 2025-09. https://www.qodo.ai/blog/ [not opened: qodo.ai refused. The Hugging Face card `Qodo/deep_code_bench` gives neither the question count nor the method]
- Qodo-Embed-1 (1.5B and 7B), 2025-02. Hugging Face model records [opened 2026-12-11: confirmed]
- Claim that Claude Code's creator said early versions used a local vector database and "agentic search generally works better" (no URL in the first pass) [not found: no primary source on a reachable host]

### Structure

- SCIP repository and organisation. https://github.com/scip-code/scip [opened]
- crates.io: `scip` 0.10.0 (2026-09-03), `tree-sitter-tags` 0.27.2 (2026-11-07), `stack-graphs` 0.14.1, `tree-sitter-graph` 0.12.0, `rmcp` 3.13.0 (2026-12-09). https://crates.io [opened]
- scip-java getting started; rust-analyzer `cli/scip.rs`; scip-typescript, scip-python, scip-clang READMEs. GitHub [opened]
- github/stack-graphs (archived 2025-09-09). https://github.com/github/stack-graphs [opened]
- Glean, Kythe, Joern repositories. GitHub [opened]
- CodeQL terms and conditions. https://raw.githubusercontent.com/github/codeql-cli-binaries/main/LICENSE.md (the first pass cited securitylab.github.com) [opened 2026-12-11: confirmed]
- PyCG, Salis et al., arXiv 2103.00587 [opened 2026-12-11: confirmed]
- Jarvis, Huang et al., arXiv 2305.05949 [opened 2026-12-11: nothing taken]
- "Static JavaScript Call Graphs: A Comparative Study", Antal et al., arXiv 2405.07206 [opened 2026-12-11: corrected]

### Retrieval

- SWE-bench, Jimenez et al., arXiv 2310.06770, 2023-10. [opened 2026-12-11: confirmed]
- Practical Code RAG at Scale, Galimzyanov et al., arXiv 2510.20609, 2025-10. [opened 2026-12-11: corrected]
- SWE-Tester, Soni et al., arXiv 2601.13713, 2026-01. [opened 2026-12-11: corrected]
- Embeddings vs. Grep, Xue et al., arXiv 2611.20455, 2026-11. [opened 2026-12-11: corrected]
- CoIR README. https://raw.githubusercontent.com/CoIR-team/coir/main/README.md [opened]
- CoIR, Li et al., arXiv 2407.02883 [opened 2026-12-11: confirmed]
- Qwen3-Embedding README. https://raw.githubusercontent.com/QwenLM/Qwen3-Embedding/main/README.md [opened]
- Snowflake Arctic Embed README [opened]; CodeSage README [opened]
- CoRNStack / CodeRankEmbed, Suresh et al., arXiv 2412.01007, and the Hugging Face model record `nomic-ai/CodeRankEmbed` [opened 2026-12-11: confirmed]
- EmbeddingGemma, arXiv 2509.20354, and the Hugging Face model record (card gated) [opened 2026-12-11: confirmed]
- jina-code-embeddings, arXiv 2508.21290, and the Hugging Face records for it and SFR-Embedding-Code [opened 2026-12-11: corrected]
- bge-code-v1, Hugging Face model record [opened 2026-12-11: confirmed]
- CORE-Bench, Zhang et al., arXiv 2606.11864 [opened 2026-12-11: confirmed]
- CoRet, Fehr et al., arXiv 2505.24715 [opened 2026-12-11: corrected]
- cAST, Zhang et al., arXiv 2506.15655 [opened 2026-12-11: corrected]
- "How Does Chunking Affect Retrieval-Augmented Code Completion?", Wu et al., arXiv 2605.04763 [opened 2026-12-11: confirmed]
- Agentless, arXiv 2407.01489 [opened 2026-12-11: nothing taken]
- RepoGraph, arXiv 2410.14684 [opened 2026-12-11: confirmed]
- LocAgent, arXiv 2503.09089 [opened 2026-12-11: corrected]
- CoSIL, arXiv 2503.22424 [opened 2026-12-11: nothing taken]
- OrcaLoca, arXiv 2502.00350 [opened 2026-12-11: corrected]
- KGCompass, arXiv 2503.21710 [opened 2026-12-11: nothing taken]
- LARGER, Hu et al., arXiv 2605.16352 [opened 2026-12-11: corrected]
- "Reliable Graph-RAG for Codebases: AST-Derived Graphs vs LLM-Extracted Knowledge Graphs", Chinthareddy, arXiv 2601.08773 [opened 2026-12-11: corrected]
- RAPTOR, arXiv 2401.18059 [opened 2026-12-11: confirmed]
- Code-Craft, arXiv 2504.08975 [opened 2026-12-11: confirmed]
- RepoUnderstander (now "Alibaba LingmaAgent"), arXiv 2406.01422 [opened 2026-12-11: confirmed]
- "Deep Agentic Search for Repository-Level Code Question Answering: An Empirical Study", Oskooei et al., arXiv 2608.01507 [opened 2026-12-11: corrected]
- GrepRAG ("Better Call Grep"), arXiv 2601.23254 [opened 2026-12-11: nothing taken]
- ContextBench, arXiv 2602.05892 [opened 2026-12-11: confirmed]
- Agent Retrieval Bench, arXiv 2607.24882 [opened 2026-12-11: nothing taken]
- CodeRAG-Bench, arXiv 2406.14497 [opened 2026-12-11: corrected]
- SWE-Search, arXiv 2410.20285 (tree search over agent runs, not retrieval) [opened 2026-12-11: nothing taken]
- Zoekt design doc. https://raw.githubusercontent.com/sourcegraph/zoekt/main/doc/design.md [opened 2026-12-11: confirmed]
- GitHub Blackbird, "The technology behind GitHub's new code search", 2023-02-06 [not opened: github.blog redirects to a refused host]

### Model side and MCP

- RULER. https://github.com/NVIDIA/RULER [opened]; NoLiMa. https://github.com/adobe-research/NoLiMa [opened]
- Chroma, "Context Rot: How Increasing Input Tokens Impacts LLM Performance", Hong, Troynikov and Huber, 2025-07-14. https://research.trychroma.com/context-rot [opened 2026-12-11: corrected]; repository https://github.com/chroma-core/context-rot [opened]
- Lost in the Middle, Liu et al., TACL 2024. https://aclanthology.org/2024.tacl-1.9/ [opened 2026-12-11: confirmed]
- LongCodeBench, arXiv 2505.07897 [opened 2026-12-11: nothing taken]
- Anthropic, Claude Opus 4.6 announcement, 2026-02-05. https://www.anthropic.com/news/claude-opus-4-6 [opened; wording corrected by #149]
- Anthropic prompt caching docs. https://platform.claude.com/docs/en/build-with-claude/prompt-caching [opened]; compaction docs [opened]
- OpenAI cookbook, "Prompt Caching 201". https://raw.githubusercontent.com/openai/openai-cookbook/main/examples/Prompt_Caching_201.ipynb [opened]
- Gemini and Vertex context caching docs [not opened: ai.google.dev and cloud.google.com not allowed]. Used instead: Google's Gemini cookbook, `quickstarts/Caching.ipynb`. https://raw.githubusercontent.com/google-gemini/cookbook/main/quickstarts/Caching.ipynb [opened 2026-12-11; the claim was corrected from it]
- SWE-agent ACI docs. https://github.com/SWE-agent/SWE-agent/blob/main/docs/background/aci.md [opened]
- SWE-agent, arXiv 2405.15793 [opened 2026-12-11: confirmed]
- MCP specification repository, 2026-07-28 changelog and `tools.mdx`. https://github.com/modelcontextprotocol/modelcontextprotocol [opened, changelog checked by me]
- MCP versioning page and draft changelog. https://modelcontextprotocol.io/specification/versioning [opened 2026-12-11, **new**]
- MCP security best practices, 2026-07-28. https://modelcontextprotocol.io/specification/2026-07-28/basic/security_best_practices [opened 2026-12-11: nothing taken]
- rmcp. https://github.com/modelcontextprotocol/rust-sdk [opened]
- Serena, GitHub MCP server, Context7, CodeGraphContext, code-graph-rag, cased/kit, mcp-language-server. GitHub [opened]
- AGENTS.md. https://github.com/agentsmd/agents.md [opened]
- Agentic AI Foundation announcement, 2025-12-09. https://openai.com/index/agentic-ai-foundation/ and Anthropic's post of the same day [opened 2026-12-11: confirmed]
- Gloaguen et al., "Evaluating AGENTS.md: Are Repository-Level Context Files Helpful for Coding Agents?", arXiv 2602.11988, v1 2026-02-12, v3 2026-09-29 [opened 2026-12-11: corrected]
- Lulla et al., "On the Impact of AGENTS.md Files on the Efficiency of AI Coding Agents", arXiv 2601.20404 [opened 2026-12-11: corrected]
- Khatri, "Do Context Files Help Coding Agents? A Two-Agent Ablation Study on Real Repositories", arXiv 2607.27250; REALM 2026 workshop. https://aclanthology.org/2026.realm-1.5/ [opened 2026-12-11: corrected]
- llms.txt. https://github.com/AnswerDotAI/llms-txt [opened]
- Ahrefs llms.txt study, 2026-05 [not opened: ahrefs.com refused]
- Invariant Labs tool poisoning, 2025-04-01 [not opened: invariantlabs.ai refused]. Their repository https://github.com/invariantlabs-ai/mcp-injection-experiments was opened instead
- CyberArk, 2025-05-30 [not opened: host refused]
- Willison, "The lethal trifecta for AI agents: private data, untrusted content, and external communication", 2025-06-16. https://simonwillison.net/2025/Jun/16/the-lethal-trifecta/ [opened 2026-12-11: confirmed]
- Spotlighting, Hines et al., arXiv 2403.14720 [opened 2026-12-11: corrected]
- CaMeL, "Defeating Prompt Injections by Design", Debenedetti et al., arXiv 2503.18813 [opened 2026-12-11: confirmed]
- OWASP MCP Security Cheat Sheet. https://raw.githubusercontent.com/OWASP/CheatSheetSeries/master/cheatsheets/MCP_Security_Cheat_Sheet.md (owasp.org not allowed) [opened 2026-12-11: nothing taken]

### Grounding and evaluation

- Anthropic Citations and Search results docs. https://platform.claude.com/docs/en/build-with-claude/citations [opened]
- "We Have a Package for You!", Spracklen et al., arXiv 2406.10279 (USENIX Security 2025 not confirmed on the pages opened) [opened 2026-12-11: confirmed]
- CloudAPIBench ("On Mitigating Code LLM Hallucinations with API Documentation"), Jain et al., arXiv 2407.09726 [opened 2026-12-11: corrected]
- De-Hallucinator, Eghbali and Pradel, arXiv 2401.01701 [opened 2026-12-11: confirmed]
- "LLM Hallucinations in Practical Code Generation", Zhang et al., arXiv 2409.20550 [opened 2026-12-11: nothing taken]
- Citation-Grounded Code Comprehension, Arafat, arXiv 2512.12117 [opened 2026-12-11: confirmed]
- CiteEval, Xu et al., arXiv 2506.01829 [opened 2026-12-11: corrected]
- OpenAI, "Why we no longer evaluate SWE-bench Verified", 2026-02-23. https://openai.com/index/why-we-no-longer-evaluate-swe-bench-verified/ [opened 2026-12-11: confirmed]
- OpenAI, "Separating signal from noise in coding evaluations", 2026-07-08. https://openai.com/index/separating-signal-from-noise-coding-evaluations/ [opened 2026-12-11: confirmed]
- Epoch AI benchmark reviews [not opened: epoch.ai refused]
- SWE-bench Pro, Deng et al., arXiv 2509.16941 [opened 2026-12-11: confirmed]
- SWE-rebench, arXiv 2505.20411 [opened 2026-12-11: nothing taken]
- SWE-bench-Live, arXiv 2505.23419 [opened 2026-12-11: nothing taken]
- SWE-QA, arXiv 2509.14635 [opened 2026-12-11: confirmed]
- SWE-QA-Pro, arXiv 2603.16124 [opened 2026-12-11: confirmed]
- CodeAssistBench, arXiv 2507.10646 [opened 2026-12-11: confirmed]
- RepoQA, arXiv 2406.06025 [opened 2026-12-11: confirmed]
- CoReQA 2501.03447; RepoBench 2306.03091; CrossCodeEval 2310.11248; Long Code Arena 2406.11612; CoSQA+ 2406.11589. Titles checked; no claim taken from any of them [opened 2026-12-11: nothing taken] (five sources)
- LLM-as-judge in software engineering, arXiv 2502.06193 [opened 2026-12-11: nothing taken]
- SE-Jury (first titled SWE-Judge), arXiv 2505.20854 [opened 2026-12-11: nothing taken]
- TRACE ("Comparing Developer and LLM Biases in Code Evaluation"), arXiv 2603.24586 [opened 2026-12-11: nothing taken]
- Patch evaluation, Shi et al., arXiv 2511.10865 (source of Fleiss κ 0.31) [opened 2026-12-11: corrected]
- AugmentQA: "You make your evals, then your evals make you", Chen and Zemlyanskiy, 2025-03-26. https://www.augmentcode.com/blog/you-make-your-evals-then-your-evals-make-you-introducing-augmentqa [opened 2026-12-11: corrected]
- Sourcegraph, "How to evaluate Sourcegraph on your own codebase", Stephanie Jarmak, 2026-07-31. https://sourcegraph.com/blog/how-to-evaluate-sourcegraph-on-your-own-codebase [opened 2026-12-11: confirmed]

### New sources added by the #149 check

All opened 2026-12-11 in full text. See 3.10.

- Bellam, "How Much Do Structural Tools Help Small Coding Agents? A Pre-Registered Scale Study of Code Localization", arXiv 2610.33958, 2026-10. https://arxiv.org/abs/2610.33958
- Hu et al., "Analyzing and Mitigating Cost-Inefficient Behaviors in Coding Agents", arXiv 2609.30725, 2026-09. https://arxiv.org/abs/2609.30725
- Yu et al., "CodeNib: A Multi-View Data System for Serving Repository Context to Coding Agents", arXiv 2607.25431, 2026-07. https://arxiv.org/abs/2607.25431
- Adkins and Trapaidze, "The Recall Trap", arXiv 2608.14838, 2026-08. https://arxiv.org/abs/2608.14838
- Xu and Wu, "Stale Instruction Files Override the Code in Coding Agents", arXiv 2610.30571, 2026-10. https://arxiv.org/abs/2610.30571
- Ghimire and Damian, "Does the Agent's Map Match the Territory?", arXiv 2611.29916, 2026-11. https://arxiv.org/abs/2611.29916
- Bhola et al. (SuperAGI), "Code Isn't Memory", arXiv 2606.22417, 2026-06 [vendor]. https://arxiv.org/abs/2606.22417
- Xu, "Does a Language Server Save Tokens for Coding Agents?", arXiv 2608.13568, 2026. https://arxiv.org/abs/2608.13568

---

## 13. Corrections after verification (issue #149)

Checked on 2026-12-11 by a follow-up session that could reach arxiv.org, huggingface.co, aclanthology.org and most vendor sites. The check read the part of each paper that holds the number, not only the abstract. A claim that could not be found on the page counts as not found, not as confirmed. Vendor-measured results are still marked [vendor].

### 13.0 Counts

104 sources were tagged [excerpt], counting each paper or page separately:

- **opened: 88**
  - confirmed: 35;
  - corrected: 31 (at least one claim was wrong, overstated or misattributed);
  - nothing taken: 22 (opened, but the document took no specific claim from them).
- **not opened: 15.** Hosts refused, or redirected to refused hosts: Cursor forum, Cline blog, the sourcegraph/cody pull request, GitHub blog (twice), Cognition (three posts), jxnl.co, Qodo DeepCodeBench, Gemini caching docs, Ahrefs, Invariant Labs, CyberArk and Epoch AI. Their claims stay unverified, and the text says so where they are used.
- **not found: 1.** The quote attributed to Claude Code's creator.

The check also corrected the wording of one source that was already [opened] (the Claude Opus 4.6 needle score), and added eight new sources (3.10).

### 13.1 What changed

Each entry gives the old wording, the new wording and the source. Minor date, title and author fixes are only in section 12.

**Retrieval evidence (bears on 5.7):**

1. **Practical Code RAG at Scale** (arXiv 2510.20609, sec. 3 and Table 1). 3.3 and Summary.
   - Old: "BM25 with word-level identifier splitting was 'the most effective and practical'…"
   - New: BM25 over plain words. The paper says "no stemming or identifier de-camelization is applied".
2. **Practical Code RAG at Scale**, same paper. 3.3.
   - Old: "dense encoders consistently won, at about 100x the latency".
   - New: only hosted Voyage encoders won clearly (nDCG 0.72 against 0.57). The open E5-large was 0.59 against 0.57, and the authors recommend BM25 over it.
3. **Embeddings vs. Grep** (arXiv 2611.20455, Table 3 and lockbox results). 3.3.
   - Old: "With whole-file BM25 and identifier expansion, BM25 matches dense retrieval. Fusing… 0.609… 0.550… 0.507."
   - New:
     - Whole-file BM25 alone still trails dense on Recall@10.
     - The expansion that closes the gap is a language model writing identifiers into the query, not model-free splitting.
     - 0.609 / 0.550 / 0.507 are development figures. Held-out figures are 0.551 / 0.533 / 0.432.
     - The encoder is CC-BY-NC.
4. **Deep Agentic Search** (arXiv 2608.01507). 3.3, and cited in 4 and 5.7.
   - Old: "a semantic index scored 65.2% against 46.2% for a grep sub-agent… 42% of agent failures…"
   - New:
     - It compares a flat agent with a vector index against a planner with a grep sub-agent, so index and architecture are confounded.
     - The gap is 6–50 points by model and narrows in larger repositories.
     - The 41.8% is of the sub-agent design's failures only.
5. **Cursor, "Improving agent with semantic search".** 3.1; cited in 4 and 5.7 as "Cursor's A/B test" for plain-language questions.
   - Old: "Grep plus embeddings beat either alone."
   - New: adding semantic search to grep beat grep alone. Semantic-only was not tested. The A/B test covered all agent requests, not plain-language questions.
6. **Cursor's semantic-search phase-out.** Summary, 3.1, 3.1.1 and 5.7.
   - Old: "in mid-2026, its staff said it was phasing semantic indexing out in favour of a local regex index."
   - New: forum replies not opened, and no official source says so. Instant Grep shipped in November 2025, and the March 2026 post says semantic indexes continue.
7. **Cursor, "Fast regex search".** 3.1.
   - Old: "Regex from 16.8 s to 13 ms on a monorepo."
   - New: the two numbers come from different calls in an illustrative chart. Chromium calls fell from about 11–18 s to under 35 ms.
8. **Cursor, "Securely indexing large codebases".** 3.1.1.
   - Old: "p99 time to index from 4.03 h to 21 s."
   - New: p99 time to first query.
9. **CORE-Bench** (arXiv 2606.11864, Table 17). Claim confirmed; new detail added to 3.3 and the 5.7 table. On issue-to-edit localisation:
   - CodeRankEmbed: 12.1 against BM25's 13.0;
   - Qwen3-Embedding-0.6B: 17.0.
10. **CoRet** (arXiv 2505.24715, Table 1). 3.3.
    - Old: "A call-graph-aware dense retriever added at least 15 points of recall."
    - New: most of the 15 points comes from fine-tuning. The call graph added 0–6.
11. **cAST** (arXiv 2506.15655). 3.3.
    - Old: "+4.3 Recall@5 over fixed line chunks."
    - New: +1.8 to +4.3 on code-to-code, and +0.7 to +1.1 on plain-language-to-code.
12. **SWE-Tester** (arXiv 2601.13713, Table 2). 3.3.
    - Old: "BM25 precision collapses as k grows: 3.4% at top-30", under Repository size.
    - New: moved to Lexical retrieval. It is a ranking cut-off (87.7% recall at 3.4% precision), not a size effect.
13. **CodeRAG-Bench** (arXiv 2406.14497). 3.3.
    - Old: "retrieval gains on repository-level tasks are 'rather limited'."
    - New: that quote is about retrieving from the web. Retrieving from the repository improved GPT-4o on SWE-bench by 21 points.

**Graph and summary evidence (bears on the Summary and 3.3):**

14. **Graph gains** (RepoGraph, LocAgent, OrcaLoca, LARGER). Summary and 3.3.
    - Old: "consistent single-digit-point gains… LocAgent 92.7%… OrcaLoca 83%… LARGER +12–14."
    - New:
      - LocAgent and OrcaLoca figures are levels, not gains. Their gains over the same model are about +4 and +4.7.
      - LARGER's gain is over other agents on LocBench (+6 to +10 on MuLocBench).
      - Agents with a separate graph tool trailed plain grep agents with GPT-5.2.
      - "Steady" or "consistent" is too strong.
15. **AST graph against model-built graph** (arXiv 2601.08773, Tables 1 and 3). 3.3.
    - Old: "about 70x more to index… no clear gain."
    - New: 40–70x graph-build time, 9–21x end-to-end cost, and it did worse (13/15 against 15/15). The study has 3 Java repositories and 15 questions each.
16. **Code-Craft and RepoUnderstander.** 3.3. Numbers confirmed, with caveats added:
    - Code-Craft's queries were generated from its own summaries;
    - RepoUnderstander's +18.5% relative is +3.3 points absolute.

**Vendor rows (3.1):**

17. **Sourcegraph.** Summary and 3.1.
    - Old: "dropped embeddings for keyword search plus a code graph, for scale and upkeep"; "works as well as embeddings"; the recall figure cited to the 7.0 post.
    - New:
      - The stated reasons were privacy, upkeep and scale.
      - The retrieval is adapted BM25 plus other signals, with no code graph named.
      - The quote was not found.
      - The 0.120→0.272 figure is from "How to evaluate Sourcegraph on your own codebase" (2026-07-31). There, about 74% of tasks were grep-solvable.
18. **Augment Context Engine MCP.**
    - Old: "+70–80% quality."
    - New: "+30–80%" (30% for Cursor with Composer-1).
19. **JetBrains Context.**
    - Old: "MCP and command line; returns locations, not code… 68% fewer agent runs… 205 SWE-bench tasks plus internal tasks."
    - New:
      - It uses a command line and agent hooks. MCP and "locations, not code" were not found.
      - The figure is 68% fewer turns, with 59% lower latency and 48% lower cost, over 205 + 175 + 1,953 tasks.
20. **Greptile.**
    - Old: "small experiment"; "code graph plus embeddings of plain-language summaries".
    - New: a single worked example (n = 1). The architecture claim was not found.
21. **GitHub Docs.**
    - Old: "'external ingest'… text search until the index is ready… since 2026, CLAUDE.md."
    - New:
      - The docs call it "semantic indexing for non-GitHub repositories".
      - Text search until the index is ready was not found.
      - CLAUDE.md is accepted as an alternative, with no date given.
22. **Zed.**
    - Old: "Removed its semantic index in 2024."
    - New: it removed the index in March 2024, rebuilt it in April 2024, limited it to staff in October 2024, and deleted the crate in September 2025.

**Model side, context files and security:**

23. **Gloaguen et al., "Evaluating AGENTS.md"** (arXiv 2602.11988, v1–v3). Summary and 3.5.
    - Old: "context files lowered task success… developer-written ones gave about +2–4 points, not significant in one version of the abstract… keep human ones to minimal requirements"; Summary: "Short, human-written ones help a little."
    - New:
      - v2 and v3 find no general improvement and no significant effect.
      - Developer files gave +2.4 points (p = 0.21). No version of the abstract mentions significance.
      - Repository overviews "are not helpful".
      - File length had no significant effect.
      - The advice is to keep human files to instructions not discoverable in the code.
24. **Lulla et al.** (arXiv 2601.20404).
    - Old: "at the same success."
    - New: the figures are medians, and correctness was not measured.
25. **Khatri** (arXiv 2607.27250).
    - Old: "ACL 2026 workshop."
    - New: REALM 2026 workshop, published by the ACL. Correctness is bounded within 10–15 points.
26. **Chroma, "Context Rot".**
    - Old: "Near-miss distractors hurt more than noise."
    - New: at the same length, similar distractors hurt more than unrelated filler, and filler alone also hurts.
27. **Claude Opus 4.6** (already [opened]).
    - Old: "That is still a quarter of needles missed."
    - New: MRCR is an average match score, not a needle count.
28. **Gemini caching.**
    - Old: "implicit and explicit caches."
    - New: Gemini 4 models use implicit caching only. This comes from Google's cookbook; the docs were not opened.
29. **Spotlighting** (arXiv 2403.14720, sec. IV). 3.9 and 7.2.
    - Old: "The authors warn that data marking may not suit code."
    - New: they note datamarking may be ineffective for some inputs, code among them, and suggest encoding instead. Encoding works only with strong models.
30. **SWE-agent** (arXiv 2405.15793, Table 3). Claims confirmed, and the ablation numbers are now in 3.4.

**Grounding and evaluation:**

31. **CloudAPIBench** (arXiv 2407.09726, Tables 2–3). 3.6.
    - Old: "only 38.6%… index-gated retrieval adds 8 points."
    - New:
      - The 38.6% is GPT-4o only.
      - The +8.2 comes from retrieval gated on a missing index entry or low model confidence.
      - Always retrieving cut common-API accuracy by 39 points.
32. **CiteEval** (arXiv 2506.01829, Table 3). 3.6. New: ALCE-style NLI scores correlate weakly with human judgement.
33. **Model-as-judge** (arXiv 2511.10865, Table 1; TRACE). 3.7.
    - Old: "Rubrics and fact lists agree with humans better than holistic grades. The human ceiling is low: Fleiss κ 0.31."
    - New:
      - κ 0.31 is for 3 raters with their own rubrics. A shared rubric reached 0.66.
      - No source compared fact lists with holistic grades.
34. **Product test sets** (Sourcegraph, AugmentQA). 3.7.
    - Old: "They mine questions from pull requests and issues… fact recall with a judge… confirm with online metrics."
    - New:
      - Sourcegraph mines pull requests and scores without a model.
      - Augment mines real use and scores keyword recall.
      - Neither page mentions online metrics.
35. **JavaScript call graphs** (arXiv 2405.07206, Table VI). 3.2.
    - Old: "recall falling on dynamic features."
    - New: recall is 49–91% by tool, measured against the union of edges the tools found. Dynamic-feature recall is not measured.

### 13.2 Do the corrections touch a recommendation, the embeddings gate, the evaluation design or decision 0029?

**Plainly: no recommendation, gate, bar or answer in decision 0029 is wrong because of a corrected number.** None of them rested on a single number that turned out false. But several were argued from evidence that is now weaker or more qualified, and the new 2026 work bears on some of them. In detail:

- **Recommendations (Summary, 5.1–5.6).** Not changed by a correction.
  - The "steady few points" claim for static graphs is now qualified (14, 15).
  - The new studies in 3.10 add that graph tools offered beside search can raise cost or add nothing once embeddings are present.
  - The design already places graph data inside `search`, `map` and fact cards, and caps output size, which is what that evidence favours.
- **Embeddings gate (5.7).** The gate itself (+5 points recall@10 on plain-language questions, no loss on identifier questions, a time budget) is unaffected. It is a measurement, and a measurement is what the evidence asks for. Its *reasoning* is weaker on four points and stronger on three:
  - Weaker:
    - Practical Code RAG's plain-language win is a hosted encoder (2).
    - Cursor's A/B test was not about plain-language questions and had no semantic-only arm (5).
    - Deep Agentic Search confounds index and agent design (4).
    - The fusion numbers use a non-permissive encoder (3).
  - Stronger:
    - Held-out fusion still clearly beats properly configured BM25 (0.551 against 0.432) (3).
    - Qwen3-Embedding-0.6B (now confirmed Apache-2.0) beats BM25 on CORE-Bench and as a reranker.
    - A pre-registered independent study found embeddings, not graph tools, carried the gain for small agents (3.10).
  - The "Against" side is also weaker: Cursor dropping embeddings is unverified (6).
- **Evaluation design (6).** No corrected number changes the test set, the three tiers or the bars. The evidence found bears on the method (see 13.3).
- **Decision 0029.** Of the eleven answers, 1 (embeddings as a measured M4 experiment), 2 (MCP after M2) and 4 (no generated prose) rest on corrected or new evidence. The other eight do not. Answers 3, 5, 6, 7, 8, 9 and 11 rest on design or measured disk sizes that the check did not touch. Answer 10 is this check.

### 13.3 What should be reconsidered (for the orchestrator and Jon; not changed here)

1. **Decision 0029 answer 1 and the 5.7 candidate list.**
   - Consider listing Qwen3-Embedding-0.6B first rather than CodeRankEmbed. CodeRankEmbed did no better than BM25 on CORE-Bench issue-to-edit localisation.
   - Consider whether the gate should compare hybrid against BM25 *with* the agent rewriting queries, since that is where the gap shrinks (Embeddings vs. Grep).
   - The "For" reasoning in 5.7 should be re-cited from the corrected sources before story C4 is cut.
2. **Decision 0029 answer 2 and section 6's agent outcome check (M5).** Independent studies now exist (3.10). A code-graph MCP server raised cost 8–28% with no success gain; the main cause was large responses and lost delegation. Consider:
   - measuring cost, tokens per call and delegation as well as correctness;
   - running each task at least 3 times, with a placebo arm, paired per-task intervals and enough tasks. Sourcegraph puts about 80 paired tasks as a floor and 200 as defensible;
   - reporting grep-easy questions separately.

   This does not argue against the early slice. It argues that C1 should measure cost from the start, and that the 4,000-token default cap matters.
3. **Decision 0029 answer 4 and the context pack (5.4).** The corrected AGENTS.md study finds repository overviews "not helpful". A new study finds stale instruction files obeyed over the code. The planned pack includes "districts with one line each", which is an overview, and a pack written once goes stale. Consider:
   - keeping the pack to the MCP pointer and build and test commands;
   - stamping it with the index generation, or not writing it into the repository at all.
4. **Section 6, tier A.** Recall@k does not prove answer quality: a configuration that raised gold-file recall lowered resolve rate ("The Recall Trap", 3.10). Tiers B and C already exist for this. Consider stating that tier A bars alone never decide a retrieval change.
5. **Section 6, tier C judging.** Grade the human 10% spot check against the same per-question fact list (a shared rubric), and record judge–human agreement. A shared rubric raised human agreement from κ 0.31 to 0.66.
6. **Section 6, cheap fact checks.** AugmentQA scores recall of ground-truth keywords without a model. Consider adding required identifiers per fact to tiers A and B.
7. **5.3 invalidation.** CodeNib's incremental index repair matched a full rebuild on only 13 of 24 changes. Consider an incremental-equals-rebuild determinism test in C0.
8. **Summary wording.** The first-pass Summary statements on graphs, Sourcegraph, Cursor and context files are corrected above, so they should be read with section 13 before the SDD changes in section 9 are applied.

### 13.4 What remains unverified

- Cursor's 2026 phase-out of semantic indexing (forum only).
- Cognition's SWE-grep numbers, the DeepWiki tool names and the Devin Desktop rename.
- GitHub's +37.6% and 8x figures, and the Blackbird 25 TB index.
- Qodo's DeepCodeBench count and scores.
- Cline's reasons for not indexing.
- The Ahrefs llms.txt figures.
- Epoch AI's reviews.
- The Claude Code creator quote.
- The USENIX venue of the package-hallucination paper.
- Whether 2512.12117 is the only citation study on code.
- No CPU throughput was measured for any embedding model.
- No study of retrieval recall against repository size was found.
- The 3.10 items were read by this session once each; their numbers were not reproduced.
