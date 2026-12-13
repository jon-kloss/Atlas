// The full-window input surface (SDD 18.8). It lies under the panels: a
// panel takes its own pointer events, and everything that lands on the
// surface goes to the renderer. Keys go too, but only while focus is on the
// surface or on nothing (the page body), never inside a panel (#127). The
// surface is in the tab order first: Tab from it enters the map's keyboard
// focus, then moves on to the panels, and Shift+Tab comes back (#132).

import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { runBench } from "./bench.ts";
import { now, timerStep } from "./clock.ts";
import { Forwarder } from "./forwarder.ts";
import { classifyWheel, Gestures, WebKitGesture } from "./gesture.ts";
import { keyGoesToMap } from "./keyRule.ts";
import { BUTTON_BACK, BUTTON_FORWARD, Key, keyOf } from "./message.ts";
import { mapTakesTab, stopsDefault } from "./tabRule.ts";
import { atlasStore } from "../state/store.ts";
import { mapStrings } from "../strings.ts";
import { inShell, openTransport, type InputConfig } from "./transport.ts";


/**
 * The mouse's back and forward side buttons step through the map's view
 * history (#131) when pressed over the map, forwarded like any button. The
 * page is the app and never navigates its own history, wherever the pointer
 * is, so the listener is on the window. Its own listener, apart from the
 * forwarding handlers (decision 0006).
 */
export function stopSideNavigation(e: MouseEvent): void {
  if (e.button === BUTTON_BACK || e.button === BUTTON_FORWARD) e.preventDefault();
}

/** WebKit's trackpad gesture events (macOS). */
const GESTURE_EVENTS = ["gesturestart", "gesturechange", "gestureend"] as const;

/** Whether a building has the keyboard focus on the map (#132). */
function mapFocused(): boolean {
  return (atlasStore.getState().mirror?.focus ?? null) !== null;
}

/**
 * Wires the surface and the window to `fwd`; returns the undo. `focused`
 * says whether a building has the map's keyboard focus.
 */
export function attach(
  el: HTMLElement,
  fwd: Pick<Forwarder, "pointer" | "wheel" | "key" | "gesture">,
  focused: () => boolean = mapFocused,
): () => void {
  // Every handler reads the clock first: that is the start of the measured
  // span (decision 0006).
  // The map took the last key press and it was a Tab (#132).
  let tabTaken = false;
  // Touch pointers go through the recogniser, never as raw pointer records
  // (the map would take a finger for a mouse button): each touch event
  // sends at most one gesture record (#133).
  const touch = new Gestures();
  const webkit = new WebKitGesture();
  const touched = (
    t: number,
    type: "down" | "move" | "up" | "cancel",
    e: PointerEvent,
  ) => {
    const g =
      type === "down"
        ? touch.down(t, e.pointerId, e.clientX, e.clientY)
        : type === "move"
          ? touch.move(t, e.pointerId, e.clientX, e.clientY)
          : type === "up"
            ? touch.up(t, e.pointerId, e.clientX, e.clientY)
            : touch.cancel(e.pointerId);
    if (g) fwd.gesture(t, g, e);
  };
  const down = (e: PointerEvent) => {
    const t = now();
    if (e.pointerType === "touch") touched(t, "down", e);
    else fwd.pointer(t, "pointerdown", e);
    tabTaken = false;
    if (e.button === 1) e.preventDefault(); // no auto-scroll on middle click
    if (e.isTrusted) {
      try {
        el.setPointerCapture(e.pointerId);
      } catch {
        // The pointer is already gone.
      }
    }
  };
  const move = (e: PointerEvent) => {
    const t = now();
    if (e.pointerType === "touch") touched(t, "move", e);
    else fwd.pointer(t, "pointermove", e);
  };
  const up = (e: PointerEvent) => {
    const t = now();
    if (e.pointerType === "touch") touched(t, "up", e);
    else fwd.pointer(t, "pointerup", e);
  };
  const cancel = (e: PointerEvent) => {
    const t = now();
    if (e.pointerType === "touch") touched(t, "cancel", e);
    else fwd.pointer(t, "pointercancel", e);
  };
  // Onto a panel or out of the window: the hover target clears (#131). A
  // finger has no hover.
  const leave = (e: PointerEvent) => {
    const t = now();
    if (e.pointerType !== "touch") fwd.pointer(t, "pointerleave", e);
  };
  // WebKit on macOS (WKWebView): a trackpad pinch or twist comes only as
  // these non-standard gesture events, never as a Ctrl wheel (#398).
  // Ignored while fingers touch a screen, which the recogniser already reads.
  const gesture = (e: Event) => {
    const t = now();
    e.preventDefault(); // no page zoom
    const g = e as Event & {
      scale?: number;
      rotation?: number;
      clientX?: number;
      clientY?: number;
    };
    // Start and end always run, so no state carries into the next gesture.
    if (e.type === "gesturestart") {
      webkit.start(t);
      return;
    }
    const r =
      touch.count > 0
        ? null
        : webkit.change(t, g.clientX ?? 0, g.clientY ?? 0, g.scale ?? NaN, g.rotation ?? NaN);
    // `gestureend` carries the final scale and rotation too.
    if (e.type === "gestureend") webkit.end();
    if (r) fwd.gesture(t, r, e);
  };
  const wheel = (e: WheelEvent) => {
    const t = now();
    e.preventDefault();
    // One source per pinch: a Ctrl wheel during a WebKit gesture is dropped.
    if (webkit.dropsWheel(t, classifyWheel(e))) return;
    fwd.wheel(t, e);
  };
  // Keys whose keydown went to the map: their keyup must too, even when focus
  // moved to a panel in between, or the camera would keep moving.
  const held = new Set<string>();
  const key = (e: KeyboardEvent) => {
    const t = now();
    if (e.type === "keyup") {
      if (held.delete(e.code)) fwd.key(t, "keyup", e);
      return;
    }
    if (
      !keyGoesToMap(e.target, {
        surface: el,
        body: document.body,
        others: [document.documentElement, document],
      })
    ) {
      tabTaken = false;
      return;
    }
    const k = keyOf(e);
    if (k === Key.tab) {
      // A Tab the map does not take is the browser's: focus moves on.
      if (e.repeat || !mapTakesTab(e, focused(), tabTaken)) {
        tabTaken = false;
        return;
      }
      tabTaken = true;
      // From the body, the surface takes DOM focus so the next Tab moves on
      // from it to the first panel.
      if (document.activeElement !== el) el.focus();
    } else {
      tabTaken = false;
    }
    if (stopsDefault(k, e)) e.preventDefault();
    held.add(e.code);
    fwd.key(t, "keydown", e);
  };
  const menu = (e: Event) => e.preventDefault(); // right-drag rotates
  el.addEventListener("pointerdown", down);
  el.addEventListener("pointermove", move);
  el.addEventListener("pointerup", up);
  el.addEventListener("pointercancel", cancel);
  el.addEventListener("pointerleave", leave);
  // Capture lost without a pointerup (focus moved away): end the drag.
  el.addEventListener("lostpointercapture", cancel);
  // Not passive: the page must not scroll or zoom.
  el.addEventListener("wheel", wheel, { passive: false });
  el.addEventListener("contextmenu", menu);
  for (const type of GESTURE_EVENTS) el.addEventListener(type, gesture, { passive: false });
  window.addEventListener("keydown", key);
  window.addEventListener("keyup", key);
  window.addEventListener("mouseup", stopSideNavigation);
  window.addEventListener("auxclick", stopSideNavigation);
  return () => {
    window.removeEventListener("mouseup", stopSideNavigation);
    window.removeEventListener("auxclick", stopSideNavigation);
    el.removeEventListener("pointerdown", down);
    el.removeEventListener("pointermove", move);
    el.removeEventListener("pointerup", up);
    el.removeEventListener("pointercancel", cancel);
    el.removeEventListener("pointerleave", leave);
    el.removeEventListener("lostpointercapture", cancel);
    el.removeEventListener("wheel", wheel);
    el.removeEventListener("contextmenu", menu);
    for (const type of GESTURE_EVENTS) el.removeEventListener(type, gesture);
    window.removeEventListener("keydown", key);
    window.removeEventListener("keyup", key);
  };
}

export function InputSurface() {
  const ref = useRef<HTMLDivElement>(null);
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (!inShell()) {
      // The mock backend has no map: input goes nowhere, but the page keeps
      // the shell's rules (the Tab rule, no history navigation), so a
      // browser can check them.
      const drop = { pointer: () => {}, wheel: () => {}, key: () => {}, gesture: () => {} };
      return attach(el, drop);
    }
    let cancelled = false;
    let undo = () => {};
    (async () => {
      const config = await invoke<InputConfig>("input_config");
      const transport = await openTransport(config);
      if (cancelled) {
        transport.close();
        return;
      }
      const fwd = new Forwarder(transport);
      const detach = attach(el, fwd);
      undo = () => {
        detach();
        fwd.close();
      };
      el.focus();
      await invoke("input_page_info", {
        info: {
          crossOriginIsolated: self.crossOriginIsolated,
          timerStepMs: timerStep(),
          transport: config.transport,
        },
      });
      if (config.bench) {
        await runBench(config.bench, config.transport, fwd, {
          surface: el,
          status: setStatus,
          cancelled: () => cancelled,
        });
      }
    })().catch((e: unknown) => {
      console.error("atlas: input forwarding did not start", e);
      setStatus(`Input forwarding did not start: ${String(e)}`);
    });
    return () => {
      cancelled = true;
      undo();
    };
  }, []);

  return (
    <>
      <div
        ref={ref}
        className="input-surface"
        tabIndex={0}
        role="application"
        aria-label={mapStrings.surfaceLabel}
      />
      {status && (
        <section className="panel bench-status" aria-live="polite">
          {status}
        </section>
      )}
    </>
  );
}
