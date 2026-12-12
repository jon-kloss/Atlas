# 0035: The instance cap stays hard; cross-fades get a reserved share of it

Date: 2026-12-12. Decided by the orchestrator, because Jon handed the decision over. Answers the fades question raised by the M1 frame benchmark.

## What Jon said

Asked "Which should give way: fewer cross-fades, or a different cap rule while a fade is in progress?", Jon answered: "you decide and keep work moving".

## The conflict

SDD 4.2 says a level switch "cross-fades over 200 ms". SDD 19 and decision 0004 cap a frame at 4,000 instances, merged blocks included. A cross-fade draws the old form and the new form together, so it needs room under the cap. On the M1 Mac gate run (`docs/reports/m1/m1-mac-frame.json`) the steady scene already sits at 4,000, and `popped_fade_share` was 0.885 in 3D and 0.949 in 2D: about 9 in 10 changes cut.

## Decision

1. The cap stays hard. No frame draws more than 4,000 instances or 200 draw calls, during a fade or not. The cap is what the frame budget was measured against, and it is not loosened for an effect.
2. A change that cannot fit both forms under the cap cuts. That stays the fallback and is not a failure.
3. The selector keeps a share of the cap free for fades, so that most changes do fade. The steady scene is chosen against the cap less that reserve. The size of the reserve is set by measurement on the scripted fly-over, aiming for `popped_fade_share` at or under 0.25, and spending no more than 15% of the cap (600 instances). When more changes ask to fade than the reserve holds, those nearest the screen centre fade first.
4. `popped_fade_share` stays a reported row with no budget. The frame-time and cap rows are the gate.

## Follow-up

- A story implements point 3 and re-measures. Jon re-runs the M1 frame benchmark on the Mac afterwards, together with the re-run owed for bug #276.
- If the reserve cannot reach 0.25 within 600 instances, the story reports the curve and the orchestrator brings it back to Jon.
- Jon can overturn any point here; this record says what was assumed in his place.

## Outcome (2026-12-12, #278)

Measured on the scripted fly-over at 1,000,000 buildings in a Linux container (headless selection): a 600-instance reserve alone leaves 0.476 (3D) and 0.656 (2D) of changes cutting; 0.25 would need about 1,000 and 1,400. The orchestrator signed off one addition to point 2: a change with no room keeps its old form for up to 200 ms and fades when room frees, and cuts after that. With it the shares are 0.238 (3D) and 0.359 (2D). 2D misses the aim; accepted for now and put to Jon in `docs/plan/QUESTIONS.md`. Selection time rose from about 0.20 ms to 0.25 ms mean, accepted.

## Mac result and Jon's answer (2026-12-12)

On the M1 Mac at main a585a92 the popped share is 0.21 in 3D and 0.33 in 2D. Jon accepts 0.33 in 2D for now. It is looked at again when he sees 2D on screen.
