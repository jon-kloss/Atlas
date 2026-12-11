# Queued questions for Jon

Smaller questions with the orchestrator's working assumption. Raised at the next checkpoint. Answered ones move to `docs/decisions/`.

| # | Question | Working assumption | Raised |
| --- | --- | --- | --- |
| 3 | Exact model and memory of the M1 Mac. SDD 19 says MacBook Air, 8 GB | Whatever the first benchmark report shows; a difference from the SDD machine is stated in the gate report | 2026-12-11 |
| 4 | Host labels for the two machines' report files (decision 0015) | `m1-mac` and `win-6700xt` | 2026-12-11 |
| 5 | SDD 22 says Mac App Store is excluded because transparency needs a Tauri setting. Since Tauri 2.12.1 that setting is a no-op, though wry still uses a private WebKit key. No change proposed; noted in case you want the SDD wording updated | Leave the SDD as it is | 2026-12-11 |
| 6 | SDD 4.3 first survey: what bounds the city in the quarter-turned packing rule, and does a container's border count towards area in step 2? Needed for M1, not M0 | For the synthetic city only (#5): north-south extent is the step 2 width, the city grows east, and bordered rectangles are counted | 2026-12-11 |
| 7 | SDD 18.5 says far tiles draw "one merged block per module". A whole-city view of 1,000,000 files has over 30,000 modules, above the 4,000-instance cap, so #7 also plans one merged block per district | Allow district-level blocks as an extension of the merged-tile idea (SDD 24's fallback is "lean on merged tiles") | 2026-12-11 |
| 8 | Decision 0017 accepts Linux as missing for M0. Should a Linux layering research story run between M0 and M1? | Yes, one `type:research` story before M1 | 2026-12-11 |
| 9 | SDD 4.3 step 2: the formula `sqrt(1.12 x area)` leaves about 10.7% free, but the text says "at least 12%". Which is meant? Needed for M1 layout | Formula as written (10.7%); used for the synthetic city in #5 | 2026-12-11, found by the #5 session |

Answered: items 1 and 2 (Intel laptop, Linux) became decision 0017.
