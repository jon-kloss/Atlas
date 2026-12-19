# Following a call without a destination · #623

**Recommendation.** Start beside the blocks. Keep a focused diagram as an optional way to compare branches. Both use the same trail. This is a design judgement from a task walkthrough, with no participant or timing claim.

## Try both

The [isolated page](../../ui/e2e/trail-prototype/index.html) lives only in the UI research fixture. On the existing UI Vite dev server (`pnpm dev` in `ui`), its path is `/e2e/trail-prototype/?variant=blocks` or `?variant=flow`. The bottom switch also takes left and right arrows when focused. State stays in memory. Picking another origin or changing fixtures restarts the trail. No new app route, repository reads, persistence or execution.

1. Start at `order.rs#submit`. Incoming shows `handle` and `retry`. Follow upstream to the request, then Back. Arrows always point caller to callee. In the compact view, find both callers in one list and locate their files on the map. The diagram places both against the fork simultaneously and gives up the spatial context.
2. Compare the two saves at line 14 with the other file's save at 17. Open **Source 14:19**. Either design takes one action from Method view. The diagram keeps both directions visible when the compact list needs scrolling. Only the first invocation has a simulated recorded span. Likely and Possible are inferred. No import, trace annotation or reverse walk establishes a runtime sequence.
3. Zoom and switch to 2D. Follow the card save, then retry. Recursion points back to itself. Return to step 1 at the cycle, or use Back and Forward. Take the ledger branch instead. A new branch replaces forward history. Closing source leaves the chain intact. Switch grouping to compare the same visits by container or file. **Collapse to here** starts fresh at the current node.
4. Start at service Store. Open Billing (four file pairs, five references), then a pair, then the source. The driver import ends at file level. There is no SDK method to follow. From a module such as cart, only boundary links count. Changing grouping changes presentation, never the scope of the selected node. A container lights contributing files without drawing a false single origin.
5. Switch to 65,536 files. Start at file `src/group1/f1.rs`. Page through imports with **Show more**. Start at `src/group7/f7.rs` and reveal the hub. Filter origins by path for files and modules beyond the first menu. Press Enter on a unique match. Use Alt+Left/Right for history and 2 to toggle the projection. The map honours reduced motion and the trail has no animation.

## Evidence and reuse

| Existing surface | Keep | Missing |
| --- | --- | --- |
| Focus (#536), [block scene](../../ui/src/workspace/scene.ts) | Selection, camera snapshots, incoming/outgoing colours, capped bundling, dimming | Keep a separate history with the explored direction. A selected file ribbon shows the strongest confidence per peer. Use the list for exact counts and kinds. |
| Connections and [Rust queries](../../crates/atlas-app/src/repo/queries.rs) | getConnections for neighbours, getEdgeSites for source lines | Container rows merge by far file and kind, keeping highest confidence. Filtering afterwards can overcount. Symbol queries omit self links. Site rows deduplicate by file and line, losing same-line identity. |
| Path between, #581, [Flows](../../ui/src/workspace/Flows.tsx) | Shortest paths when both ends are known, confidence, grain and explicit direction | The block tool asks for two files. A file path cannot establish a method chain. A symbol definition line is distinct from a caller site. |
| SDD §§6–7 entry-point flows | Forks, repeat stop, 40-step bound, provenance | This walk has no default spine, playback or automatic next hop. A derived flow is a possible path. Only dated trace evidence supports an observation. |

**#661** should return bounded directional continuations with distinct pair and reference totals after confidence and hub filtering. Include endpoint IDs, owning file IDs, signatures or ordinals for overloads, kind, confidence, line and column/span, and explicit file-only or missing evidence. The fixture uses file plus unique local name for the two saves. Never disambiguate real overloads by spelling. Stop at unavailable external code and explain unresolved dynamic dispatch.

**#662** should extend Connections beside blocks with that drill-down and a list equivalent for every gesture. Keep Possible off, show hub counts separately and avoid promoting imports to calls. **#663** should retain repository-scoped IDs, incoming/outgoing traversal, per-hop framing, grouping and selection across code tabs. Invalidate stale steps on removal or repository change.

## Scale and verification

### What the first comparison showed

These are unedited [GitHub Actions Chromium captures](https://github.com/jon-kloss/Atlas/actions/runs/50451629334) at 1280 × 720 on the Linux e2e runner, commit `db876fa9`. With the same fork, the compact view needs a scroll to see the second save target. The focused view shows both at once. Keep the compact view for orientation and expose the switch at the fork.

| Beside blocks | Focused flow |
| --- | --- |
| ![Incoming callers beside the selected order file](dependency-trail/beside-blocks.png) | ![Two callers and three call sites around submit](dependency-trail/focused-flow.png) |

The [dense overview](dependency-trail/dense.png) recorded 2,034 building instances, 8 labels and 150 ribbons. The outgoing fan hides much of the map even at the cap. The revised default previews up to five file pairs per direction from the current top-level page, or five sites in Method view. **Show all (cap 150)** restores the dense comparison. Keep the complete filtered totals in the list.

### Reproduction and costs

The small graph has eight files and ten references including one Possible. The large case uses the [block demo generator's](../../ui/src/workspace/geometry.test.ts) exact 2,048-folder distribution, paths, IDs and heights. Services, logical modules and source excerpts are synthetic overlays. It adds 256 imports at the fork and 4,096 distinct dependants of one hub. That gives 4,362 site records. A file-level fork with Possible off has 260 outgoing references across 259 pairs. The prototype scans the site array once per selection/filter, groups in memory and presents five rows per page at each level. It caps history at 40 and reuses the scene's 4,000 buildings, 60 labels and 150 ribbons. Production should page before crossing the API.

[Playwright coverage](../../ui/e2e/trail-prototype.spec.ts) runs in the existing Actions e2e job. In its **e2e-report** artifact open the trail test attachments for the two views, second invocation, large overview and `large-frame.json` counters. These are Chromium observations only.

For #641, repeat cold and warm selection, group changes, first and subsequent pages, source open and Back on both fixtures and a real index. Separate query and transfer time, UI memory and row count, selection-to-lit latency, frame p50/p95/p99 and cap counters by renderer and reference host. Include hub on/off, Possible, reduced motion and keyboard traversal. Counterbalance view order for developer trials and score caller identification and exact file/line/column separately, recording wrong turns and time. Native integration and hardware measurements remain open.
