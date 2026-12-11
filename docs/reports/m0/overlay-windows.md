# Overlay check: Windows

Story #11. How to run and what to look for: `overlay-run.md`.

**Status: not run yet.** To be filled in on the Windows desktop, Radeon RX 6700 XT (decision 0001). The cloud session that built the shell has no display and no GPU and did not see this system.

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

Dev build, and the bundled executable (`pnpm --dir ui tauri build --bundles nsis`, then `target\release\atlas-app.exe`, see `overlay-run.md`), each with `--layering child` and `--layering content`.

## Start-up facts

Paste the `atlas overlay-check:` start-up line and one frame-count line for each run.

```
child, dev:
content, dev:
child, release:
content, release:
```

## What was seen

Answer yes, no or a short description. See `overlay-run.md` for what each row means.

| Check | child, dev | content, dev | child, release | content, release |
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

One screenshot per working mode, saved next to this file as `overlay/windows-<mode>.png`.

## Notes

- WebView2 is a child window over the parent window's DirectX 12 swap chain. wry issue 1331 needed the parent to drop `WS_CLIPCHILDREN`; tao has not set it on top-level windows since 0.24 (tao#839), so no window-style change is made here.
- With `transparent: true` Tauri paints the window background with softbuffer (GDI) on each `WM_PAINT`. The shell never asks for redraws, so this should only happen on resize and expose, but watch for flicker while resizing.
- Check that `surface.present_mode` is `Fifo` and note the backend (`Dx12` expected).

## Verdict

Overlay works on Windows: yes / no / partly. If no layering mode works, docked layout is the fallback (SDD 18.8, 24) and Jon decides with the #16 numbers (decision 0016).
