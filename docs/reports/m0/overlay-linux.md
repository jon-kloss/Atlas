# Overlay check: Linux

Story #11. Result: **the overlay does not work on Linux with the approach used for macOS and Windows.** This was expected (see `docs/plan/research-m0.md`) and is accepted as missing for M0 (decisions 0001 and 0017). The shell builds, starts and renders on Linux; only the layering fails.

## Machine and what was run

| Item | Value |
| --- | --- |
| Host label | `cloud-linux` (a cloud container, not a desktop) |
| OS | Ubuntu 24.04 container, Linux 6.18 kernel |
| CPU and cores | Intel Xeon @ 2.10 GHz, 4 cores |
| GPU | none; Mesa llvmpipe (software Vulkan) |
| Display | Xvfb virtual X server, 1400 x 900, 24 bit, no window manager, no compositor |
| WebKitGTK | `libwebkit2gtk-4.1` from the Ubuntu archive |
| Date | 2026-12-11 |

The release-like build (assets embedded, `--features tauri/custom-protocol`) was started under Xvfb with `--overlay-check`, once per layering mode, and the virtual screen was captured with ImageMagick `import -window root` after about 12 seconds:

```
cargo build -p atlas-app --features tauri/custom-protocol
Xvfb :77 -screen 0 1400x900x24 &
DISPLAY=:77 target/debug/atlas-app --overlay-check --layering child
DISPLAY=:77 import -window root linux-xvfb-child.png
```

## What happened

Start-up facts (child mode; content mode is the same apart from `layering`):

```
atlas overlay-check: os=linux layering=child window.transparent(config)=true window.decorated=true webview.background(config)=transparent adapter="llvmpipe (LLVM 20.1.2, 256 bits)" backend=Vulkan device_type=Cpu surface.format=Bgra8UnormSrgb surface.view_format=Bgra8UnormSrgb surface.alpha_mode=Auto surface.present_mode=Fifo surface.size_px=1280x800 scale_factor=1 renderer=ok
atlas overlay-check: frames drawn=99 (19.7/s over 5.0 s) skipped zero_size=0 occluded=0 timeout=0 reconfigured=0 recreated=0 surface_lost=0 validation=0 resizes=0 instances=20000 draw_calls=10 cpu_encode_ms_avg=45.834
```

(Frame rate and encode time are from a debug build on a software rasteriser and mean nothing about real hardware.)

- **Both layering modes: only the map is visible.** The Vulkan swap chain covers the whole window; no panel and no text appear (`overlay/linux-xvfb-child.png`; the content-mode capture was identical).
- **The webview itself works.** With the renderer forced to fail (`WGPU_BACKEND=metal`, so no surface is created) the same window shows both panels and the text, loaded from the bundled files under the strict content security policy (`overlay/linux-xvfb-webview-only.png`). The transparent page shows black where the map would be, because Xvfb has no compositor.
- `surface.alpha_mode=Auto`: the llvmpipe X11 surface did not offer `Opaque`.

Why: tao builds a GTK3 top-level window, and on X11 its raw window handle is that top-level X window. WebKitGTK paints into the same GTK window through GTK's drawing, while the Vulkan swap chain presents straight to the X window, so whichever presents last wins; with a frame every vsync the map always wins. There is no stacking between the two because they are not separate surfaces. On Wayland the same handle is the top-level `wl_surface`, with the same conflict. The swap chain is opaque from the X server's point of view either way.

Not tried here (no time box left for it and no real desktop): a real X11 desktop with a compositor, Wayland, NVIDIA or AMD drivers.

## Candidate routes

Each needs a separate surface for the map that sits *below* the webview in the window's own stacking, which neither Tauri nor tao provides today.

1. **Child X11 window under the webview (X11 only).** Create a child X window of the top-level, give it to wgpu, and keep it below WebKitGTK's GDK window (`XLowerWindow`, or create it first). wry's `build_as_child` exists only on X11. Needs `unsafe` Xlib or x11rb calls. Does not cover Wayland, which is the default on current GNOME and KDE.
2. **Wayland subsurface below the main surface.** Create a `wl_subsurface` of the window's `wl_surface`, place it below (`place_below`), and give it to wgpu. GTK3 does not expose this cleanly; it needs raw Wayland calls and care with GTK's own subsurfaces. Covers Wayland only.
3. **Offscreen rendering into a GTK widget under a `gtk::Overlay`.** Render with wgpu to a texture, share it with GTK (dmabuf export into a `GtkGLArea`, or a CPU copy as a fallback), and stack the WebKitGTK widget above it in a `gtk::Overlay`. Works on X11 and Wayland and is how GTK itself expects layering, but costs a copy or a dmabuf path per frame and depends on Vulkan external-memory support in wgpu.
4. **Docked layout** (SDD 18.8): the map in its own rectangle beside opaque panels. It still needs the map in a separate surface from the webview, so it shares the work of routes 1 to 3; it does not avoid it.

Route 3 looks most likely to work on both display servers; routes 1 and 2 are cheaper per frame but need one implementation per display server. This is the input for the Linux research story planned between M0 and M1 (decision 0017, orchestrator's follow-up).

## Verdict

Overlay on Linux: **not working** with a wgpu surface on the Tauri window. Linux gate rows stay "missing (accepted for M0, decision 0017)".
