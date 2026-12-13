## Summary

15 required rows: 12 pass, 0 fail, 0 inconclusive, 0 not valid, 0 missing, 2 missing and accepted (decision 0017), 1 deferred (decision 0024).

Rows that read `missing` were not measured. They are not passing. Nothing is failing, inconclusive, not valid or missing, and every JSON file was read. Rows that are accepted gaps or deferred are still not passes.

The M1 gate (SDD 23.1) is three things: byte-identical layout across two runs, a 500-commit replay that moves under 2% of plots per 100 commits, and five developers who each find three named things in an unfamiliar repository. The determinism row is judged on the M1 Mac only (decision 0001); Windows is deferred (decision 0024) and the Linux desktop and Intel laptop do not exist (decision 0017).

## Required rows


### Layout determinism

| Measurement | Place | Budget | Value | Status | Detail | Machine facts | Commit | Report |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Lock identical across two runs | macOS arm64, the M1 reference Mac | two cold runs give a byte-identical lock for every repository (SDD 23.1) | 5 of 5 repositories identical | pass |  | Darwin 1, cpu, 8 threads, 16 GiB | `0123456789ab` | `m1-mac-layout-determinism-ripgrep.json, m1-mac-layout-determinism-tokio.json, m1-mac-layout-determinism-excalidraw.json, m1-mac-layout-determinism-django.json, m1-mac-layout-determinism-bevy.json` |
| Lock identical across two runs | Windows x64 | two cold runs give a byte-identical lock for every repository (SDD 23.1) |  | deferred (decision 0024) | Windows is deferred (decision 0024); it must build and pass CI, its behaviour is not verified |  |  |  |
| Lock identical across two runs | Linux desktop | two cold runs give a byte-identical lock for every repository (SDD 23.1) |  | missing (accepted, decision 0017) | no such machine (decision 0017); owed before 1.0 |  |  |  |
| Lock identical across two runs | Intel laptop | two cold runs give a byte-identical lock for every repository (SDD 23.1) |  | missing (accepted, decision 0017) | no such machine (decision 0017); owed before 1.0 |  |  |  |

### Layout stability, 500-commit replay

| Measurement | Place | Budget | Value | Status | Detail | Machine facts | Commit | Report |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Plots moved, worst window | ripgrep | under 2.00% of plots moved in every window of 100 commits, over 500 commits (SDD 23.1; files the commits move to another directory left out, decision 0030) | 1.00% (100 of 10000 plots) | pass | worst window: commits 200 to 300 of the replay (`aaaaaaaaaaaa` to `bbbbbbbbbbbb`); host label m1-mac | Darwin 1, cpu, 8 threads, 16 GiB | `0123456789ab` | `m1-mac-layout-replay-ripgrep-500.json` |
| Plots moved, worst window | tokio | under 2.00% of plots moved in every window of 100 commits, over 500 commits (SDD 23.1; files the commits move to another directory left out, decision 0030) | 1.00% (100 of 10000 plots) | pass | worst window: commits 200 to 300 of the replay (`aaaaaaaaaaaa` to `bbbbbbbbbbbb`); host label m1-mac | Darwin 1, cpu, 8 threads, 16 GiB | `0123456789ab` | `m1-mac-layout-replay-tokio-500.json` |
| Plots moved, worst window | excalidraw | under 2.00% of plots moved in every window of 100 commits, over 500 commits (SDD 23.1; files the commits move to another directory left out, decision 0030) | 1.00% (100 of 10000 plots) | pass | worst window: commits 200 to 300 of the replay (`aaaaaaaaaaaa` to `bbbbbbbbbbbb`); host label m1-mac | Darwin 1, cpu, 8 threads, 16 GiB | `0123456789ab` | `m1-mac-layout-replay-excalidraw-500.json` |
| Plots moved, worst window | django | under 2.00% of plots moved in every window of 100 commits, over 500 commits (SDD 23.1; files the commits move to another directory left out, decision 0030) | 1.00% (100 of 10000 plots) | pass | worst window: commits 200 to 300 of the replay (`aaaaaaaaaaaa` to `bbbbbbbbbbbb`); host label m1-mac | Darwin 1, cpu, 8 threads, 16 GiB | `0123456789ab` | `m1-mac-layout-replay-django-500.json` |
| Plots moved, worst window | bevy | under 2.00% of plots moved in every window of 100 commits, over 500 commits (SDD 23.1; files the commits move to another directory left out, decision 0030) | 1.00% (100 of 10000 plots) | pass | worst window: commits 200 to 300 of the replay (`aaaaaaaaaaaa` to `bbbbbbbbbbbb`); host label m1-mac | Darwin 1, cpu, 8 threads, 16 GiB | `0123456789ab` | `m1-mac-layout-replay-bevy-500.json` |

### Findability, 3D

Rule applied (decision 0028): the gate passes when all five participants find all three targets in 3D within 180 seconds per target. A participant who finds fewer than three fails the row. The 2D results are shown under Information and do not fail the gate.

| Measurement | Place | Budget | Value | Status | Detail | Machine facts | Commit | Report |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Targets found in 3D | P1 | five participants each find three targets in 3D within the time limit (SDD 23.1, decision 0028) | 3 of 3, slowest 60 s | pass |  | host label m1-mac |  | `findability/results/P1.toml` |
| Targets found in 3D | P2 | five participants each find three targets in 3D within the time limit (SDD 23.1, decision 0028) | 3 of 3, slowest 60 s | pass |  | host label m1-mac |  | `findability/results/P2.toml` |
| Targets found in 3D | P3 | five participants each find three targets in 3D within the time limit (SDD 23.1, decision 0028) | 3 of 3, slowest 60 s | pass |  | host label m1-mac |  | `findability/results/P3.toml` |
| Targets found in 3D | P4 | five participants each find three targets in 3D within the time limit (SDD 23.1, decision 0028) | 3 of 3, slowest 60 s | pass |  | host label m1-mac |  | `findability/results/P4.toml` |
| Targets found in 3D | P5 | five participants each find three targets in 3D within the time limit (SDD 23.1, decision 0028) | 3 of 3, slowest 60 s | pass |  | host label m1-mac |  | `findability/results/P5.toml` |
| Targets found in 3D | All five participants | five participants each find three targets in 3D within the time limit (SDD 23.1, decision 0028) | 15 of 15 | pass | 5 of 5 participants recorded |  |  |  |

## Information (no verdict)

| Item | Machine or participant | Detail | Report |
| --- | --- | --- | --- |
| Findability, 2D (no verdict, decision 0028) | P1 | 3 of 3, slowest 75 s | `findability/results/P1.toml` |
| Findability, 2D (no verdict, decision 0028) | P2 | 3 of 3, slowest 75 s | `findability/results/P2.toml` |
| Findability, 2D (no verdict, decision 0028) | P3 | 3 of 3, slowest 75 s | `findability/results/P3.toml` |
| Findability, 2D (no verdict, decision 0028) | P4 | 3 of 3, slowest 75 s | `findability/results/P4.toml` |
| Findability, 2D (no verdict, decision 0028) | P5 | 3 of 3, slowest 75 s | `findability/results/P5.toml` |

## Files

Reports read:

- `m1-mac-layout-determinism-bevy.json` (layout-determinism, m1-mac)
- `m1-mac-layout-determinism-django.json` (layout-determinism, m1-mac)
- `m1-mac-layout-determinism-excalidraw.json` (layout-determinism, m1-mac)
- `m1-mac-layout-determinism-ripgrep.json` (layout-determinism, m1-mac)
- `m1-mac-layout-determinism-tokio.json` (layout-determinism, m1-mac)
- `m1-mac-layout-replay-bevy-500.json` (layout-replay, m1-mac)
- `m1-mac-layout-replay-django-500.json` (layout-replay, m1-mac)
- `m1-mac-layout-replay-excalidraw-500.json` (layout-replay, m1-mac)
- `m1-mac-layout-replay-ripgrep-500.json` (layout-replay, m1-mac)
- `m1-mac-layout-replay-tokio-500.json` (layout-replay, m1-mac)
