# M3 self-run findability

Five developers each try three targets in 3D and three in 2D on unfamiliar
code (SDD §§23.3 and 24, decision 0042). This kit reports coverage only.
The M1 P1 rule stays in M1.

## Prepare a packet

Before recruitment, confirm the prompt wording, no-search condition,
native view, reset and timing rules below with the study owner. Confirm
all targets are selectable in the chosen bundle. A repository check only
confirms paths and symbol text at the pins.

- Assign P1 through P5 once each to distinct developers. Keep the assignment
  list private. A file can establish a unique ID, never a unique human.
- Supply one shared Atlas revision as a bundled desktop app with its full
  commit ID, an unrelated practice folder, the four clean pinned folders
  with a revision list, and an empty private local return folder per person.
  Use a fresh session without saved task selections. No demonstrations,
  maps, previews or tours of the test projects.
- Give each person only [START.md](participant/START.md),
  [RESULT.toml](participant/RESULT.toml), their sheet and the
  [cards](participant/cards) directory from `participant/`. Keep the
  [task key](../../m1/findability/tasks.toml), validator output, other
  sheets and returns out of the packet. Card names identify tasks without
  revealing the answers. No facilitator is needed.

| Sheet | First block | Second block |
| --- | --- | --- |
| [P1](participant/P1.md) | ripgrep 3D | excalidraw 2D |
| [P2](participant/P2.md) | ripgrep 2D | excalidraw 3D |
| [P3](participant/P3.md) | excalidraw 3D | ripgrep 2D |
| [P4](participant/P4.md) | excalidraw 2D | ripgrep 3D |
| [P5](participant/P5.md) | ripgrep 3D | excalidraw 2D |

The familiarity screen substitutes tokio for ripgrep and django for
excalidraw without changing order or mode. A familiar pair excludes that
person. Each prompt starts from the whole native map with Structure and
no selection. Start at the last word, stop on correct inspector selection
or at 180 seconds. The participant instructions specify rounding and skips.

## Validate returns

Check each return privately for identifying details, including comments,
and match its build and ID to the assignment. Keep stopped notices private
and leave their slots missing. Collect only `P1.toml` through `P5.toml` in
`results/` beside this README. Never replace a duplicate silently.

In GitHub Actions the workspace tests exercise the kit with synthetic
returns. The equivalent harness command for an Actions job is

```sh
cargo run --locked -p atlas-bench -- findability check --milestone m3
```

Use `--dir <kit>` for a staged copy with `participant/` and optional
`results/`. Add `--repos <root>` to inspect the pinned Git objects under
each repository name. The validator embeds the M1 task definitions at
build time. It reads no M1 or teaching returns.

A successful check means the data is well formed. Read the completion
count and each slot’s status separately. Six timed attempts complete a
slot even if all timed out. A skip carries no seconds and leaves the slot
incomplete. An absent file stays missing. A missing row, unexpected ID,
ineligible return, mixed build, wrong order or invalid time is an error.
Preserve raw outcomes and wrong selections by mode. Never impute times.

## Separate evidence

Keep optional post-session flow descriptions outside `results/`. They are
exploratory. Run the [teaching protocol](../../teaching/README.md) separately
with fresh participants to avoid prior exposure. Keep explain, front door,
where to change, recall and predict in its own sheets and validator
(`atlas-bench teaching check`). Decisions 0039 and 0040 set no teaching
threshold here. Neither exercise changes timed coverage.
