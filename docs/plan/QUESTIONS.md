# Queued questions for Jon

Smaller questions with the orchestrator's working assumption. Raised at the next checkpoint. Answered ones move to `docs/decisions/`.

| # | Question | Working assumption | Raised |
| --- | --- | --- | --- |
| 1 | The integrated-Intel reference laptop (SDD 19) is not available (decision 0001). Borrow one, substitute a named machine, or accept the row as missing at the M0 gate? | Row stays "missing"; the gate report cannot recommend an unconditional go | 2026-12-11, at the planning checkpoint |
| 2 | No Linux desktop is available, and research says the simple overlay approach is not expected to work on Linux (`research-m0.md`). Options: (a) boot Linux on the PC and add a Linux overlay story to M0; (b) accept Linux as missing at the M0 gate and do a Linux research story before M1; (c) have a cloud session try X11 under a virtual display for a functional check only, with no timing | (b), plus (c) if cheap | 2026-12-11, at the planning checkpoint |
| 3 | Exact model and memory of the M1 Mac. SDD 19 says MacBook Air, 8 GB | Whatever the first benchmark report shows; a difference from the SDD machine is stated in the gate report | 2026-12-11 |
| 4 | Host labels for the two machines' report files (decision 0015) | `m1-mac` and `win-6700xt` | 2026-12-11 |
| 5 | SDD 22 says Mac App Store is excluded because transparency needs a Tauri setting. Since Tauri 2.12.1 that setting is a no-op, though wry still uses a private WebKit key. No change proposed; noted in case you want the SDD wording updated | Leave the SDD as it is | 2026-12-11 |
| 6 | SDD 4.3 first survey: what bounds the city in the quarter-turned packing rule, and does a container's border count towards area in step 2? Needed for M1, not M0 | For the synthetic city only (#5): north-south extent is the step 2 width, the city grows east, and bordered rectangles are counted | 2026-12-11 |
| 7 | SDD 18.5 says far tiles draw "one merged block per module". A whole-city view of 1,000,000 files has over 30,000 modules, above the 4,000-instance cap, so #7 also plans one merged block per district | Allow district-level blocks as an extension of the merged-tile idea (SDD 24's fallback is "lean on merged tiles") | 2026-12-11 |
