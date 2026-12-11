# Overlay check: macOS

Story #11. How to run and what to look for: `overlay-run.md`.

**Status: run by Jon on 2026-12-11, dev build, both layering modes.** Written up by the orchestrator from what Jon reported in the session and two screenshots he sent of the `child` run; rows Jon did not report on are marked so. The bundled `.app` was run only for the input benchmark (`m1-mac-input.json`, layering `child`), where the window and map worked; its panels were not separately checked.

## Machine

| Item | Value |
| --- | --- |
| Host label | m1-mac |
| OS version | macOS 26.2 Tahoe |
| CPU and cores | Apple M1 Pro, 8 cores, 16 GiB (MacBook Pro; SDD 19 names an M1 MacBook Air with 8 GB) |
| GPU | Apple M1 Pro (Metal) |
| Display, resolution and scaling | built-in display; not recorded |
| Commit | `3f0fed1aa152b9f48b3c223a61c8824da2379c70` |

## What was run

Dev build and bundled `.app` (both required: tauri#13415 reports a white background only when bundled), each with `--layering child` and `--layering content`.

## Start-up facts

Paste the `atlas overlay-check:` start-up line and one frame-count line for each run.

```
child, dev: not pasted
content, dev: not pasted
child, bundled: not run with --overlay-check
content, bundled: not run
```

## What was seen

Answer yes, no or a short description. See `overlay-run.md` for what each row means.

| Check | child, dev | content, dev | child, bundled | content, bundled |
| --- | --- | --- | --- | --- |
| Moving city visible | yes | yes (Jon: "works too") | not checked | not run |
| Panels drawn over the city | yes (screenshots) | yes (reported, no detail) | not checked | not run |
| Text drawn over the city | yes, crisp (screenshots) | not reported | not checked | not run |
| City shows through the translucent panel | yes, faintly (screenshot with buildings behind it) | not reported | not checked | not run |
| Nothing shows through the opaque panel | yes (screenshot) | not reported | not checked | not run |
| Resize keeps both layers aligned | yes | not reported | not checked | not run |
| Flicker (when) | none reported | not reported | not checked | not run |
| Window see-through to the desktop | no | not reported | not checked | not run |

## Screenshot

Jon sent two screenshots of the `child` run in the session (whole city with both panels; street level with buildings behind both panels). They are not saved in the repository yet.

## Notes

- Tauri 2.13 needs no private-API flag for transparency (since 2.12.1).
- Known risk found in source (wgpu-hal 31.0.1, raw-window-metal 1.1.0): wgpu adds its `CAMetalLayer` as a *sublayer* of the view it is given. In `--layering content` that view already holds the WKWebView, so the map layer may be added above the webview and cover the panels. `--layering child` attaches the map first and adds the webview afterwards; this is why it is the default. Which one works is exactly what this run answers.

Also seen by Jon: dragging the map moves it, dragging on a panel does not; zooming fills the window with the city. During the input benchmark (bundled, `child`) he saw "extreme juttering"; whether that was only the synthetic events moving the camera is not established.

## Verdict

Overlay works on macOS: yes, in both layering modes in the dev build (`child` checked in detail, `content` reported working). Not checked: panels in the bundled app, moving between displays. If no layering mode works, docked layout is the fallback (SDD 18.8, 24) and Jon decides with the #16 numbers (decision 0016).
