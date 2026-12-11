# Orchestrator status

The orchestrator's memory. A fresh orchestrator resumes from this file, `AGENTS.md`, `dependency-map.md` and the open issues and pull requests.

Last updated: 2026-12-11

## Phase

**Phase 4 (run the build), milestone M0.** Jon gave the go-ahead on 2026-12-11.

**M0 GATE, partial (2026-12-11, after Jon's Mac runs; reports on `main`):** frame PASS (p99 6.55 ms, max 12.19 ms), index PASS (27.9 s cold), overlay WORKS on macOS in both layering modes, **input latency FAILS** on every transport (`invoke` p99 8.3 ms against 4 ms; looks like events waiting one 120 Hz frame for the main thread; unproven). The Mac is an M1 Pro with 16 GiB, not the SDD's M1 Air. Bug #50 (opus, `story/50-input-latency-main-thread`) is diagnosing; it will send a SIGN-OFF REQUEST before building a fix; anything touching an SDD decision goes to Jon. Windows runs deferred by Jon (decision 0024): no longer blocking, owed before 1.0. No M1 story starts until the input row passes or Jon decides. Hourly orchestrator sweep re-enabled.

**Bug #50 state (2026-12-11 15:50 UTC):** session `session_014AC4RAqnMYj3yWkKZocium` sent its diagnosis: main thread blocks in the vsync'd swap-chain acquire (Metal `nextDrawable`), forwarded events wait behind it (about 85% sure; reproduced in shape under Xvfb). Signed off: PR A = diagnostics + `--input-present-mode no-vsync` (Refs #50) for Jon to A/B on the Mac; PR B = swap-chain thread behind an opt-in flag. Making PR B the default changes the SDD 18.6 table: Jon's call, to be asked with the Mac numbers. Second problem: WebKit's 1 ms timer step gives an error bound of 3.4 ms, so a pass needs p99 <= 0.6 ms; session is to propose clock options; any change to the error model or decision 0006 goes to Jon.

**Bug #50, Mac A/B (2026-12-11, build 11c3947, reports on `main`):** vsync run invoke p99 20.6 ms (worse than the first run's 8.3; `outside_frame` p99 20.5 ms and page round trip p99 252 ms, so a backlog outside the render pass too; acquire p99 8.0 ms, waited in 30% of passes). no-vsync diagnostic run: invoke p99 4.3 ms, p50 0.44 ms, error 2.4 ms (would read inconclusive); acquire still up to 4.7 ms. Reading: the acquire wait is a large part of the cause but not all of it. Numbers sent to the #50 session.

**Bug #50 revised diagnosis (16:15 UTC):** acquire blocking is the trigger; the synthetic generator's 1000 invokes/s (about 8x real input, with catch-up bursts) saturates the main thread and amplifies it into a queue; about 70% of passes in the vsync invoke run were skipped, probably window occluded (unconfirmed). Even with Immediate, Metal's `nextDrawable` still blocks on a free drawable. Judder is by design (synthetic keys pan left/right). Signed off: PR B (surface thread, opt-in) plus diagnostic-only `--synthetic-rate`, no-catch-up pacing, window activation and occlusion recording. For Jon after the next Mac run: (a) pace generator without bursts, (b) synthetic rate near display rate, (c) SDD 18.6 change, (d) timer error model or localhost page.

**Bug #50 PR B merged (PR #52, 2026-12-11):** opt-in `--surface-thread` (default off), diagnostic `--synthetic-rate N` and `--no-catch-up`, window brought to front, skip reasons and generator lag in the report. Nothing verified on the Mac yet; Jon has the four-run sequence (run sheet `input-run.md`, "Next Mac visit"). Issue #50 stays open until the Mac numbers and Jon's decisions.

**Bug #50, Mac run of PR #52 (build 2c42056, reports on `main`), invoke synthetic p99:** default 12.8 ms FAIL (but 40% of passes occluded, page hidden 3.9 s: window not in front at the start; needs a clean re-run); `--surface-thread` 2.46 ms, p50 0.61, error 2.59 -> INCONCLUSIVE, clean run, main-thread acquire 0, frame_overlap p99 0.41 ms, round trip p99 1.5 ms, no backlog; `--surface-thread --synthetic-rate 120 --no-catch-up` 4.7 ms (worse than 1000/s; occlusion warning at 2%). Reading: the surface thread removes the trigger; the lower event rate does not help. Decisions 14 to 16 put to Jon.

**Decision 0025 (Jon, 2026-12-11):** surface thread becomes the default (SDD 18.6 edited), benchmark rate unchanged, input row accepted for M0 when measured p99 is under 4 ms even if inconclusive. No AppKit warnings seen. #50 session told to flip the default; then one clean Mac gate run, then the M0 go/no-go.

**Bug #50 closed by PR #55 (2026-12-11):** swap-chain thread is the default (`--no-surface-thread` opts out, diagnostic); PR #53 made the bench wait for a visible window. Not verified on the Mac yet: one clean gate run and the hand checklist are with Jon. Then GATE.md recommendation and the M0 go/no-go. Bug session to be archived after the Mac run confirms.

**Research verification #149 running (21:37 UTC):** `session_014AC4RCo4wo9z19yX7TYE9Q` (opus, `story/149-verify-llm-context-sources`) in the new personal environment `atlas-research` (`env_0176VJJ3EEn7Y6CMp4UiYqps`: arxiv, huggingface and vendor sites allowed; Jon approved). It edits only `docs/research/llm-context.md`. If it says a decision in 0029 should be reconsidered, that goes to Jon.

**M1 wave 1 running (21:35 UTC):** #60 `session_014AC4RCa569AQa5Qi3YAYyP` (opus, `story/60-core-types`), #75 `session_014AC4RBptYXF5BqKxEYVEmi` (sonnet, `story/75-testrepos-history`), #145 `session_014AC4RAoJmJj6cCtq8zxRK2` (sonnet, `story/145-editor-rows`). How to start an M1 story: short prompt naming issue, branch `story/N-short-slug`, PR title, plus any extra, pointing at `docs/plan/session-brief-m1.md`; model from the issue's label; set `status:in-progress`; after merge flip newly unblocked issues from `status:blocked` to `status:ready` (check `dependency-map.md`). Planning key to issue map: A-01..A-26 = #60..#85, B-01..B-33 = #86..#118, C-01..C-30 = #119..#148.

**M1 GO (Jon, 2026-12-11, decision 0028): M1 implementation is running.** OFL-1.1 fine for fonts; planning assumptions 18 to 26 accepted. Research #54: yes to all eleven (decision 0029); SDD section-9 changes applied when each phase's stories are cut; C0 folded into #62 and #71; verification follow-up session owed (needs arxiv.org and vendor hosts allowed). First wave started: #60, #75, #145. Research stories #119, #120 start as lanes free up. Shared-file rule: `atlas-app/src/shell.rs` stories one at a time.

**Research #54 delivered (PR #56, `docs/research/llm-context.md`, 1,098 lines):** session went idle waiting on a cancelled macOS CI job without sending its report; orchestrator read the document directly, re-ran the job, and relayed the summary and its 11 questions to Jon (2026-12-11 19:15 UTC). Half the sources were read only as search excerpts (arxiv and vendor blogs blocked). No stories until Jon decides. Merge PR #56 when CI is green; then archive the session.

**M1 PLANNED, CHECKPOINT WITH JON (2026-12-11):** 89 stories drafted by three sub-agents (data pipeline 26, layout/scene/renderer 33, interface/gate 30; plans from reading SDD and code, versions checked on crates.io/npm that day, nothing compiled), reconciled by the orchestrator, created as issues #60 to #148 in milestone M1 with labels; `dependency-map.md` and `backlog.md` updated; QUESTIONS 17 to 27 added. Key-to-issue map kept in the scratchpad only (`m1_map.json`); the issues carry their planning key. Ready at start: #60, #75, #119, #120, #145. Longest chain 13. **Waiting for Jon's go before any M1 implementation session** (HANDOFF section 5 checkpoint). Hourly sweep must NOT start M1 stories before that.

**M0 IS A GO (Jon, 2026-12-11, decision 0027).** Phase is now: M1 planning (HANDOFF section 5): detail the M1 backlog into full stories, labels, GitHub milestone, dependency map; then checkpoint with Jon BEFORE starting any M1 implementation session. Research #54 (LLM context) still running; no stories from it until Jon has read it.

**M0 GATE READY FOR JON (2026-12-11):** clean Mac input run on 5f10bb4: invoke p99 2.52 ms, INCONCLUSIVE (error 3.0), accepted per decision 0025. Gate: 4 pass, 0 fail, 1 inconclusive, 2 missing (Windows, deferred), 5 accepted-missing. Recommendation in GATE.md: go for M1 on macOS with five items carried forward. Asked Jon for go/no-go. Decision 0026 (hidden-window run = not valid in gate) to be built by the #50 session. PR #57 merged (bench restarts a hidden transport).

**Mac gate run on 2384492 (thread default), 2026-12-11:** NOT CLEAN. invoke synthetic p99 9.6 ms FAIL with WARNING: 39% of passes occluded and page hidden 13.3 s during the invoke transport (after the visible-wait passed); round trip p95 435 ms. Thread worked (main-thread acquire 0, frame_overlap p99 0.29 ms). Real hand input in the same run: pointer p99 1.85 ms, wheel 1.27 ms (n about 160 each). post-message 4.6 ms and websocket 6.0 ms inconclusive, not hidden. Asked Jon what covered the window; re-run owed.

**Research #54 started (2026-12-11 17:26 UTC, Jon's request):** session `session_014AC4RDWCiEohpPSWdfDMjp` (opus, `story/54-llm-context-research`): state of the art for codebase context for LLMs, judged against SDD 12 and 16, design and implementation plan in `docs/research/llm-context.md` by PR. Research only. **No stories until Jon has read the findings and the plan.**

**STOPPED AT THE M0 GATE (2026-12-11).** All M0 stories (#2 to #16) are merged; no open bugs. `docs/reports/m0/GATE.md` shows every required row missing: the gate needs Jon's runs (list in `QUESTIONS.md`). Do not start M1 stories. When Jon's reports are committed: run `atlas-bench gate`, rewrite the Recommendation section of GATE.md, ask Jon for the go or no-go. Still allowed meanwhile: bug lane, test batches, infra follow-ups. Both hourly scheduled tasks (orchestrator sweep, merge-keeper sweep) are paused since 13:30 UTC because nothing is in flight: re-enable them when work resumes.

## Done

- Phase 1: SDD read in full; 15 questions sent; Jon answered (machines: M1 Mac and a Windows desktop with a Radeon RX 6700 XT; yes to every other assumption). Recorded as decisions 0001 to 0015.
- Phase 2: `AGENTS.md` and `CLAUDE.md` on `main`.
- Phase 3: labels and seven GitHub milestones created; M0 stories #2 to #16 written in full; `backlog.md`, `dependency-map.md`, `test-repos.md`, `research-m0.md`, `QUESTIONS.md` written.

## In progress

| Story | Session | Model | Branch | Started |
| --- | --- | --- | --- | --- |
| none | | | | |

Functional testing (decision 0020: a fresh session per batch, archived after its report). No test session running. Batch 9 (#15, bugs #43, #46, run sheets) on `edacd35`: PASS, 346 tests. Gate command checked by hand against real small reports in every role and against edited sets (pass, fail, inconclusive, vsync, mixed commits, duplicates, overlay words): all correct. #43 and #46 confirmed fixed (part 6 of #46 too). Every benchmark writes to `docs/reports/m0` by default, where the gate reads. Bug #48 filed: gate hides a broken report file as MISSING, web map rows absent from the informational table, and run-sheet steps that fail as written (`cargo run` builds need the dev server). By design, noted: the gate trusts the verdict field in a report; a real Linux input report would fill the Linux row as FAIL. Batch 8 (#12, #14, bugs #38, #39) on `d5f42c1`: PASS on Linux (Xvfb, openbox, llvmpipe), 314 tests green. Real xdotool input moves the map on all three transports and in docked layout; wrong WebSocket tokens get 403; shell-frame `path_hash` equals the bare frame suite's; deep-nesting files no longer crash; linux index 63 to 70 s on a slower VM, A/B shows no slowdown from #40 (same counts, 0 too-deep files); viewer fixes confirmed. Bug #46 filed (six bench robustness parts; the important one: shell-frame writes a normal-looking report when the page never loaded). Not filed: no too-deep counter in the index report; a 4.5 MB deeply indented Python file is counted as skipped, cause unchecked. Not yet tested by a tester: #15 gate command, bug #43. Batch 7 (#13, #16, bug #33) on `bbafa47`: PASS on Linux (Xvfb, llvmpipe, WebKitGTK falls back to WebGL2). Layout flags and precedence behave; web map bench writes its report, caps held at 1M (1,303 instances, 54 draws, 230 MB wasm heap); `cargo test -p atlas-render` 10 of 10 (the crash never reproduced locally anyway). Tester did not look at pixels for #13. Bug #43 filed (webmap bench hangs silently without the dev server; unknown `--bench` name message). Next batch: #12, #14, bugs #38, #39; also recheck the linux index time after #38. Batch 1 (#2): PASS. Batch 2 (#3): PASS on Linux, bug #20 found and since fixed. Batch 3 (#4): PASS on Linux; three minor findings, none filed as bugs: (1) a wrong pin fails in `git fetch` before the expected/actual message, so that message is unreachable (spec nit); (2) refetch silently reverts local edits in a test checkout (by design, these are caches; a warning would be nicer); (3) cosmetic tag text with a hand-edited manifest. Batch 4 (#5, #6): PASS on Linux with lavapipe (1M hash matches; independent overlap/containment check passed; viewer driven under Xvfb). Bug #25 filed (oversize target panic, medium; non-finite camera input, low). Not filed: `generate(buildings = u32::MAX)` aborts on an 85 GB allocation (absurd input). Nobody has looked at the rendered image content, only hashes. Batch 5 (#9, #10, bug #25): PASS on Linux. Index on pinned linux, 3 threads, warm cache, 4-core cloud VM: 43.8 to 44.7 s (so about at the 45 s budget on a slow box; not a gate number). Symbol spot-check by hand in 6 languages plausible. Offscreen test 10/10, no SIGSEGV. Bug #30 filed (5 s per-file limit not honoured on deep nesting; huge `--threads` exhausts memory). Not filed: `walk /dev/null` gives 0 files and exit 0. Note for M3: about half of parsed kernel C files have error nodes (macros), so an error-based metric will be noisy on C. Batch 6 (#7, #8, #11, bug #30): PASS on Linux (Xvfb, llvmpipe), with bugs. Caps held (viewer max 2,434 instances and 61 draws sampled; frame suite 4,000 and 115 over 3,600 frames); frame suite refuses a gate verdict on the software adapter; `path_hash` stable; shell starts in both layering modes, map only on Linux. Screenshots looked at: plates at whole-city view, towers at mid zoom, boxes at street level, no holes. Bugs filed: #38 (a `{a:` x 70,000 file overflows the stack and kills indexing, medium), #39 (viewer: Home/fit and far zoom lose the city, zoom-in ends inside a flat band, L shows no change, bad `--buildings` panics). Tester also saw `cargo deny check` exit 1 locally on an unused-allowance warning (ISC) with cargo-deny 0.22.3 while CI passes: fold into the infra follow-up with `--locked` and pinning cargo-deny.

Bug lane (decision 0021): #38 fixed and merged (PR #40, `4afa6db`): cause is recursion inside tree-sitter's C code when freeing a long parse stack; files with bracket depth over 2,000 are now skipped and counted in `parse_failures` (brackets inside strings count too, so a rare odd file may be skipped; no separate counter yet). Fix session's linux index runs took 78 to 87 s on its container against 44 s in batch 5: single runs on a shared VM, not a gate number, but check in the next test batch that indexing did not slow down. #39 fixed and merged (PR #42): viewer zoom limits, log lens ramp, argument errors; Home/fit did not reproduce; nothing seen on a real GPU. #43 fixed and merged (PR #44): webmap-frame and input benches give up after 30 s if the page never starts; all three bench names listed. #46 fixed and merged (PR #47): aborted or page-less bench runs exit 1, `--out` checked before the run, duplicate `--bench` refused, caps of 100,000,000 buildings and 10,000,000 frames. Part 6 (`real.*` rows with `--real-secs 0`) did not reproduce; watch for it in Jon's input report. #48 fixed and merged (PR #49): gate warns on unreadable report files and lists web map rows; `--hosts` and `--out` paths must exist; run sheets corrected (dev server or bundled build, overlay result-file rules, prerequisites). Open: bug #50 (input latency gate failure). Prerequisite lines for macOS and Windows were read from the Tauri docs source, not tried. If it shows again on ubuntu CI, reopen #33 with the log. The lock does not cover GPU work in other processes or crates. Hourly task "Atlas orchestrator hourly sweep" wakes the orchestrator. Known unfiled nit: the unknown-suite error in atlas-bench `main.rs` still echoes the full suite name.

Merge keeper: `session_014AC4RADZFphwGCq72b5tkw` (sonnet), decision 0018. Message it after every STORY COMPLETE and every merge; it also sweeps hourly through a scheduled task. It reports READY TO MERGE; the orchestrator still reviews and merges.

Bug lane (decision 0021): one fresh bug-fix session at a time, beside the three story sessions. Current: #20 in `session_014AC4RCvxTDqwdatCKozvGs` (haiku), branch `story/20-bound-label-error`. An hourly scheduled task ("Atlas bug lane sweep") wakes the orchestrator to start the next unassigned ready bug.

## Merged

- #2 Workspace scaffold, licence, CI: PR #17, squash-merged 2026-12-11 as 0043753. CI green on three systems plus licence check. Review: five nits, four fixed, one declined with reason (toolchain version in two places).
- #3 Benchmark harness and report format: PR #18, squash-merged 2026-12-11 as 09d589b. CI green on three systems. Review: one important and seven nits, all fixed. Not verified by anyone: the contents of the macOS and Windows selftest reports (CI artifacts could not be downloaded from a session). Sent to the tester as batch 2.
- #4 Test-repository fetcher: PR #21, squash-merged 2026-12-11 as 97f0c3f. All 12 pins verified against the remotes. linux fetch 22.9 s, 96,080 files, 26 case-colliding paths (cloud container). In test.
- #20 (bug) Unbounded label in error: PR #22, squash-merged 2026-12-11 as e5b29d1.
- #5 Synthetic city generator: PR #19, squash-merged 2026-12-11 as b7a816e. New crate `atlas-layout`. 1,000,000 buildings in 4.8 s (release, 4 vCPU cloud container); 1M hash 0x445afe0d04395bb4. Tested.
- #6 Renderer core: PR #23, squash-merged 2026-12-11 as b59ad63. New crate `atlas-render`; offscreen test really renders in CI on all three systems (software adapters). No timing measured. Not verified: real GPUs, HiDPI, wasm32 build. Tested; bug #25.
- #9 File walk and hashing: PR #24, squash-merged 2026-12-11 as 4978b6f. New crate `atlas-walk`. linux v7.3: 96,076 files, 1.64 GB, walk+hash 328 to 384 ms warm (4-core Xeon cloud container). 4 fewer files than `git ls-files` (1 tracked-but-ignored, 3 under a pruned `vendor/`): which is right is an M1 question. Tested.
- #10 Parse and index benchmark (gate): PR #27, squash-merged 2026-12-11. New crate `atlas-parse`, `index` suite in atlas-bench. Cloud container (Xeon 2.3 GHz, 4 logical cores, cache state unknown): 47.2 to 47.7 s total on pinned linux with 3 threads (parse 44.5 s), 132 s with 1 thread; 65,411 files parsed, 948,050 symbols, about 50% of parsed files have error nodes (macro-heavy C). **Over the 45 s budget on the cloud box; gate number must come from Jon's machines.** Tested; bug #30.
- #25 (bug) Oversize target panic, non-finite camera input: PR #26, squash-merged 2026-12-11.
- #7 Tiles, LOD, culling, caps: PR #28, squash-merged 2026-12-11 as c3cefa8. New crate `atlas-scene`, tile tree in `atlas-layout`, block pipeline in `atlas-render`. 1M city, 10,500 poses: max 4,000 instances, 115 draws; real FrameStats over 246 frames match. select 0.03 to 0.05 ms mean, 0.6 ms worst (cloud container). 26% of modules are split across leaf tiles (QUESTIONS 10). Known limit: if district blocks alone exceed the cap only ground is drawn (not reachable with 206 districts; M1). Viewer never seen on a real display. Tested; bug #39.
- #30 (bug) Per-file limit on deep nesting (cause: symbol query had no deadline), thread cap 256: PR #31, squash-merged 2026-12-11. linux counts unchanged.
- #11 Tauri shell: PR #29, squash-merged 2026-12-11 as 58d51a5. New crate `atlas-app`, `ui/`. Two layering modes (`child` default, `content`). Linux under Xvfb: map only, overlay not working (as expected; write-up in `docs/reports/m0/overlay-linux.md`). **Nothing visual verified on macOS or Windows**: run steps in `docs/reports/m0/overlay-run.md`. MPL exceptions per decision 0023. Tested on Linux only.
- #8 Frame-time capture (gate): PR #32, squash-merged 2026-12-11 as c2600a2. `frame` suite in atlas-bench, `camera_path` in atlas-scene. Full default run completed under Xvfb + lavapipe (3,600 rows, instances max 4,000, draws max 115, no gate verdict on a software adapter). **No gate number measured: needs Jon's machines.** Tested.
- #33 (bug) Random SIGSEGV in GPU tests on ubuntu CI: PR #34, squash-merged 2026-12-11. Cause not proven.

## Ready, not started

- #13 merged as `82d1981` (PR #35), 2026-12-11. Nothing in it verified on macOS or Windows; Jon's run is in QUESTIONS. #14 started in the freed lane.
- #16 merged (PR #37), 2026-12-11: `atlas-web`, wasm32 CI job, `--webmap`, `--bench webmap-frame`. Software GPU only here; Jon's run is in QUESTIONS. Story lane free; nothing left to start until #12 and #14 land (#15 blocked on them).
- #12 merged (PR #36), 2026-12-11: input surface, three transports (default `invoke`), `--bench input`, report schema v2 (`Inconclusive`, `error`). Software-renderer numbers only (p99 11 to 14 ms, meaningless). #14 is STORY COMPLETE (PR #41), re-merging main after #12; then #15.
- #14 merged (PR #41, `dcd864d`), 2026-12-11: `--bench shell-frame`, two passes (idle and busy web layer), no verdicts. Harness only proven on llvmpipe. #15 (gate report command) started: the last M0 story. After it merges: write the recommendation section of GATE.md and STOP for Jon at the M0 gate (all gate numbers need his machines).
- #15 merged (PR #45, `723b5b7`), 2026-12-11: `atlas-bench gate`, `hosts.toml`, GATE.md. Hand sections written by the orchestrator (not verified, deviations, no recommendation possible yet). Only ever run on fixtures and an empty folder.


- #9 File walk: start when a slot frees (three implementation sessions at most). #11 takes priority as soon as #6 merges.

## Waiting on Jon

Jon asked (2026-12-11) that everything needing him be collected in `docs/plan/QUESTIONS.md` and handled in one sitting. Add to that file instead of asking piecemeal; interrupt him only for something that blocks all work or a handoff section 14 stop.

- Nothing blocking. `QUESTIONS.md` items 3 to 8 have working assumptions and are raised at the M0 gate.

## Blocked

Nothing unexpected. Every story except #2 is `status:blocked` on its dependencies.

## Next actions

1. Review and merge #3, #5, #6 as each reports STORY COMPLETE; send each merge to the functional tester.
2. Start #11 (Tauri shell) as soon as #6 merges (decision 0016). Start #4 and #9 as slots free up.
3. #7 becomes ready when #5 and #6 are merged; #10 when #3, #4 and #9 are merged.
4. Ask Jon to run benchmarks as #8 and #10 merge; ask him to try the #6 viewer once merged.

## How sessions are run here

- **Never use Haiku for a session.** The Haiku bug session's `send_message` calls were held for Jon's approval; Sonnet and Opus sessions were not. Run `model:haiku` work on Sonnet. When a session goes idle without a message, read its events (`list_events`, kinds control_request and assistant) for a held message or its final report.
- Session titles always name the ticket (`Atlas #N: short title`); set the title when assigning. Archive a story session as soon as its pull request is merged, and a test session as soon as it has reported. Never give a session a second ticket (decision 0020). Archived so far: the #2 and #3 story sessions.
- Sub-sessions are cloud sessions created by the orchestrator, one story each, on the model in the story's `model:` label, each with its own fresh clone (this meets the handoff's "isolated worktree" contract). They report back with messages in the formats in `AGENTS.md`.
- Watch for sessions that claim to have read everything within seconds of starting (the #2 session did; it redid the reading when challenged). The brief now says to read first.
- Sessions have no GPU and no display. Every gate number comes from Jon's machines through report files in `docs/reports/m0/`.

## Last decisions

- 2026-12-11: decisions 0001 to 0015 (see `docs/decisions/`).
- 2026-12-11: decision 0023 (provisional, orchestrator): MPL-2.0 exceptions for five crates Tauri needs; Jon to confirm.
- 2026-12-11: no session may prompt Jon for permission; Haiku banned for sessions (addition to decision 0019).
- 2026-12-11: decision 0022: sessions keep output short; merge keeper and bug sessions report only READY, problems, or a short completion. Put this in every brief.
- 2026-12-11: decision 0021: bug lane (fresh session per bug, hourly sweep) at Jon's request.
- 2026-12-11: decision 0020: session titles match their ticket; fresh session per story and per test batch; archive when done.
- 2026-12-11: decision 0019: sessions never wait for Jon; the orchestrator answers with best effort, logs assumptions in QUESTIONS.md, and goes to Jon only with no basis for an answer.
- 2026-12-11: decision 0018: merge-keeper session added at Jon's request.
- 2026-12-11: SIGN-OFF #5 approved: SDD 4.3 formula as written (10.7% free), not the "12%" sentence; queued as QUESTIONS item 9.
- 2026-12-11: SIGN-OFF #6 approved (five API-shape changes, recorded on the issue).
- 2026-12-11: decision 0017: Linux and the integrated-Intel laptop are accepted as missing for M0; gate judged on the M1 Mac, and on macOS and Windows for the overlay.
- 2026-12-11: decision 0016: keep the SDD overlay design, add story #16 (in-webview WebAssembly comparison), start #11 early.
- 2026-12-11: orchestrator may push planning files to `main` and squash-merge story pull requests (0010).

- 2026-12-11: #75 merged (PR #150, `ff500aa`), all five CI jobs green. Nothing newly unblocked (#77, #78 also need #76, which needs #60). #60 sign-off given: NodeId as 16-digit hex string in human-readable serde formats, u64 in binary; RepoPath as a string when valid UTF-8, else bytes.
- 2026-12-11: #145 merged (PR #151), all five CI jobs green; new crate `atlas-bridge`. Left for M3 launcher verification: `Command::new` does not search the login-shell PATH on macOS, PATHEXT shims or CREATE_NO_WINDOW on Windows; one waiter thread per launch. #120 (Linux layering research) started in the free lane.
- 2026-12-11: #149 merged (PR #153), all five CI jobs green, docs only. 88 of 104 excerpt-only sources opened: 35 confirmed, 31 corrected, 22 opened with no claim taken; 15 unreachable, 1 quote not found. No answer in decision 0029 is wrong; adjustments proposed in QUESTIONS 29, assumed yes, due before C1 stories. #119 (competitor review) started.
- 2026-12-11: #60 merged (PR #152), all five CI jobs green. Orchestrator cross-checked four id test vectors against an independent xxHash3 implementation (Python `xxhash`): they match. Serde forms for later stories: NodeId is exactly 16 lower-case hex digits as a string in human-readable formats and u64 in binary; RepoPath is a string when valid UTF-8, else a byte array; enums are snake_case names; Subkind and NodeFlags plain numbers. Not verified: Windows path bytes against a real filesystem with non-Unicode names. Now ready: #61, #62, #65, #71, #76, #86, #121. Started: #86, #71, #62 (three story lanes); #119 and #120 research still running.
- 2026-12-11: #62 merged (PR #155), all five CI jobs green; new crate `atlas-graph` (in the wasm32 build check). Schema v1 leaves `text_index` to its own later story (decision 0029). Session-measured on a 4-core Xeon Linux container: 100k files + 1M symbols + 100k metrics in one transaction 4.16 s, 101 MiB (not re-measured). Not verified: macOS and Windows cache paths and permissions beyond unit tests; wasm build compiled, never run. Now ready: #61, #63, #64, #65, #76, #121. Started #76. #71 sign-off: M0 count queries kept as `count.scm` for the bench path; a later story must retire them.
