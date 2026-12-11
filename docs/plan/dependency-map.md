# Dependency map

The single record of what blocks what. Mirrored in each issue under "Dependencies". A story is `status:ready` only when everything that blocks it is merged.

## M0 Proof

| Story | Title | Blocked by | Blocks | Model | Size |
| --- | --- | --- | --- | --- | --- |
| #2 | Workspace scaffold, licence, CI | none | #3, #4, #5, #6, #9 | sonnet | M |
| #3 | Benchmark harness and report format | #2 | #8, #10, #12, #14, #15 | sonnet | M |
| #4 | Test-repository fetcher | #2 | #10 | sonnet | S |
| #5 | Synthetic city generator | #2 | #7 | sonnet | M |
| #6 | Renderer core | #2 | #7, #11 | opus | M |
| #7 | Tiles, level of detail, culling, caps | #5, #6 | #8 | opus | L |
| #8 | Frame-time capture (gate) | #3, #7 | #14, #15, #16 | opus | M |
| #9 | File walk and hashing | #2 | #10 | sonnet | S |
| #10 | Parallel parse and index benchmark (gate) | #3, #4, #9 | #15 | sonnet | M |
| #11 | Tauri shell with transparent webview | #6 | #12, #13, #14, #16 | opus | L |
| #12 | Input forwarding and latency (gate) | #3, #11 | #15 | opus | M |
| #13 | Compositing self-test and docked layout | #11 | #15 | opus | M |
| #14 | Frame capture inside the shell (gate) | #8, #11 | #15 | sonnet | S |
| #15 | M0 gate report (gate) | #8, #10, #12, #13, #14, #16 | none | sonnet | S |
| #20 | Bug: atlas-bench echoes an unbounded host label | none | none | haiku | S |
| #16 | Renderer in the webview: WebAssembly comparison (gate, informational) | #8, #11 | #15 | opus | L |

```mermaid
flowchart LR
  S2["#2 Scaffold + CI"] --> S3["#3 Bench harness"]
  S2 --> S4["#4 Repo fetcher"]
  S2 --> S5["#5 Synthetic city"]
  S2 --> S6["#6 Renderer core"]
  S2 --> S9["#9 File walk"]
  S5 --> S7["#7 Tiles + LOD + caps"]
  S6 --> S7
  S6 --> S11["#11 Tauri shell"]
  S3 --> S8["#8 Frame capture"]
  S7 --> S8
  S3 --> S10["#10 Parse + index bench"]
  S4 --> S10
  S9 --> S10
  S3 --> S12["#12 Input forwarding"]
  S11 --> S12
  S11 --> S13["#13 Self-test + docked"]
  S8 --> S14["#14 Shell frame capture"]
  S11 --> S14
  S8 --> S15["#15 Gate report"]
  S10 --> S15
  S12 --> S15
  S13 --> S15
  S14 --> S15
  S8 --> S16["#16 In-webview comparison"]
  S11 --> S16
  S16 --> S15
```

Planned waves, at most three sessions at once and never two stories in one area together unless both are `parallel-safe`:

1. #2
2. #3, #5, #6 (then #4 and #9 as slots free up)
3. #11 first, as soon as #6 merges (decision 0016: get the overlay answer early), then #7, #10
4. #8, #12, then #13 (same area as #12, so after it)
5. #14, #16
6. #15, then the gate report and stop for Jon

Longest chain: #2, #6, #7, #8, #14, #15.

## M1 to M6

Detailed when each milestone is next. See `backlog.md`.
