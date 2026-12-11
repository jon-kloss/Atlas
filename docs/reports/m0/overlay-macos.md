# Overlay check: macOS

Story #11. How to run and what to look for: `overlay-run.md`.

**Status: not run yet.** To be filled in on the M1 Mac (decision 0001). The cloud session that built the shell has no display and no GPU and did not see this system.

## Machine

| Item | Value |
| --- | --- |
| Host label | |
| OS version | |
| CPU and cores | |
| GPU | |
| Display, resolution and scaling | |
| Commit | |

## What was run

Dev build and bundled `.app` (both required: tauri#13415 reports a white background only when bundled), each with `--layering child` and `--layering content`.

## Start-up facts

Paste the `atlas overlay-check:` start-up line and one frame-count line for each run.

```
child, dev:
content, dev:
child, bundled:
content, bundled:
```

## What was seen

Answer yes, no or a short description. See `overlay-run.md` for what each row means.

| Check | child, dev | content, dev | child, bundled | content, bundled |
| --- | --- | --- | --- | --- |
| Moving city visible | | | | |
| Panels drawn over the city | | | | |
| Text drawn over the city | | | | |
| City shows through the translucent panel | | | | |
| Nothing shows through the opaque panel | | | | |
| Resize keeps both layers aligned | | | | |
| Flicker (when) | | | | |
| Window see-through to the desktop | | | | |

## Screenshot

One screenshot per working mode, saved next to this file as `overlay/macos-<mode>.png`.

## Notes

- Tauri 2.13 needs no private-API flag for transparency (since 2.12.1).
- Known risk found in source (wgpu-hal 31.0.1, raw-window-metal 1.1.0): wgpu adds its `CAMetalLayer` as a *sublayer* of the view it is given. In `--layering content` that view already holds the WKWebView, so the map layer may be added above the webview and cover the panels. `--layering child` attaches the map first and adds the webview afterwards; this is why it is the default. Which one works is exactly what this run answers.

## Verdict

Overlay works on macOS: yes / no / partly. If no layering mode works, docked layout is the fallback (SDD 18.8, 24) and Jon decides with the #16 numbers (decision 0016).
