// Trackpad and touch gestures (SDD 17.2, "Trackpad or touch", #133). Pure:
// no DOM, so Node tests can feed it recorded event sequences.
//
// - `classifyWheel` tells a mouse wheel (zoom) from a trackpad's two-finger
//   scroll (pan) and a pinch or Ctrl + scroll (zoom).
// - `Gestures` turns touch pointers into gesture records: one-finger drag
//   pans; two fingers pinch, twist or tilt; taps with one, two and three
//   fingers, and double taps.
// - `WebKitGesture` turns WebKit's non-standard `gesturestart`,
//   `gesturechange` and `gestureend` (macOS trackpad) into pinches and
//   twists. WKWebView sends a trackpad pinch only this way, never as a Ctrl
//   wheel (WebKit `WebViewImpl::magnifyWithEvent`, #398); a Ctrl wheel that
//   comes during a WebKit gesture is dropped, so a platform that sends both
//   never zooms twice.

import type { WheelClassName } from "./message.ts";

/** The facts of a `WheelEvent` the reading uses. */
export interface WheelFacts {
  deltaX: number;
  deltaY: number;
  /** `WheelEvent.deltaMode`: 0 pixels, 1 lines, 2 pages. */
  deltaMode: number;
  ctrlKey: boolean;
  /**
   * The non-standard `wheelDeltaY` WebKit and Chromium still send: a mouse
   * notch is a multiple of 120 there, while a trackpad's is `-3 * deltaY`.
   */
  wheelDeltaY?: number;
}

/**
 * A pixel-mode delta on one axis at least this large and whole is one
 * notch of a mouse wheel (Chromium and WebView2 send 100 or more per notch
 * at 100% scale; with Shift, Chromium moves it to `deltaX`). A trackpad
 * sends many small, often fractional deltas and moves both axes.
 */
export const MOUSE_NOTCH_PX = 50;

/** Whether the event looks like a mouse wheel's notch. */
function mouseNotch(e: WheelFacts): boolean {
  if (e.deltaMode !== 0) return true;
  const w = e.wheelDeltaY;
  // WebKit on macOS sends small pixel deltas for a mouse wheel too; its
  // wheelDeltaY tells them apart from a trackpad's.
  if (w !== undefined && w !== 0 && w % 120 === 0 && w !== -3 * e.deltaY) return true;
  if (e.deltaX !== 0 && e.deltaY !== 0) return false;
  const d = Math.abs(e.deltaX !== 0 ? e.deltaX : e.deltaY);
  return d >= MOUSE_NOTCH_PX && Number.isInteger(d);
}

/**
 * Which control a wheel event is (SDD 17.2): a heuristic, so its cases are
 * a table in `gesture.test.ts`. A mouse wheel zooms, with or without Ctrl,
 * at the wheel's own rate; a Ctrl wheel that is no mouse notch is a pinch;
 * other pixel deltas are a trackpad's scroll and pan.
 */
export function classifyWheel(e: WheelFacts): WheelClassName {
  if (mouseNotch(e)) return "zoom";
  if (e.ctrlKey) return "pinch";
  return "pan";
}

/** A gesture record, in CSS pixels (the forwarder scales to physical). */
export type Gesture =
  | { kind: "gesturePan"; x: number; y: number; dx: number; dy: number }
  | { kind: "gesturePinch"; x: number; y: number; scale: number }
  | { kind: "gestureTwist"; x: number; y: number; radians: number }
  | { kind: "gestureTilt"; x: number; y: number; dy: number }
  | { kind: "tap"; x: number; y: number; fingers: number; double: boolean };

/** All fingers down and up within this long (ms) ... */
export const TAP_MS = 250;
/** ... and no finger farther than this from where it went down (CSS px). */
export const TAP_SLOP = 10;
/** A second one-finger tap this soon after the first (ms) ... */
export const DOUBLE_TAP_MS = 500;
/** ... and this close to it (CSS px) is a double tap. */
export const DOUBLE_TAP_SLOP = 30;
/** Two fingers lock to a pinch once their spread changes by this ratio. */
export const PINCH_START = 1.1;
/** ... to a twist once their angle turns this far (radians, 10 degrees). */
export const TWIST_START = (10 * Math.PI) / 180;
/** ... to a tilt once both move this far vertically the same way (CSS px). */
export const TILT_START = 15;

interface Finger {
  x: number;
  y: number;
  startX: number;
  startY: number;
}

type Mode = "none" | "pinch" | "twist" | "tilt";

/** Two fingers' spread, angle and midpoint. */
interface Pair {
  dist: number;
  angle: number;
  x: number;
  y: number;
}

function pairOf(a: Finger, b: Finger): Pair {
  return {
    dist: Math.hypot(b.x - a.x, b.y - a.y),
    angle: Math.atan2(b.y - a.y, b.x - a.x),
    x: (a.x + b.x) / 2,
    y: (a.y + b.y) / 2,
  };
}

/** `a - b` wrapped into -pi..pi. */
function turn(a: number, b: number): number {
  let d = a - b;
  while (d > Math.PI) d -= 2 * Math.PI;
  while (d < -Math.PI) d += 2 * Math.PI;
  return d;
}

/**
 * Touch pointers to gestures. Feed every touch `pointerdown`,
 * `pointermove`, `pointerup` and `pointercancel`; each returns at most one
 * gesture, so each DOM event sends at most one record.
 *
 * Two fingers lock to one gesture once its threshold is passed, until a
 * finger lifts: a record carries one scale or angle.
 */
export class Gestures {
  private fingers = new Map<number, Finger>();
  /** Most fingers down at once since the first went down. */
  private most = 0;
  private started = 0;
  /** A finger left its tap slop since the first went down. */
  private moved = false;
  private mode: Mode = "none";
  /** The two fingers when the gesture locked or last sent. */
  private base: Pair | null = null;
  /** The one-finger drag's last sent point. */
  private last: { x: number; y: number } | null = null;
  /** The last one-finger tap, for a double tap. */
  private lastTap: { t: number; x: number; y: number } | null = null;

  /** Fingers down now. */
  get count(): number {
    return this.fingers.size;
  }

  down(t: number, id: number, x: number, y: number): Gesture | null {
    if (this.fingers.size === 0) {
      this.started = t;
      this.most = 0;
      this.moved = false;
    }
    this.fingers.set(id, { x, y, startX: x, startY: y });
    this.most = Math.max(this.most, this.fingers.size);
    this.relock();
    return null;
  }

  move(_t: number, id: number, x: number, y: number): Gesture | null {
    const f = this.fingers.get(id);
    if (!f) return null;
    f.x = x;
    f.y = y;
    if (Math.hypot(x - f.startX, y - f.startY) > TAP_SLOP) this.moved = true;
    if (this.fingers.size === 1 && this.most === 1) return this.drag(f);
    if (this.fingers.size === 2) return this.pair();
    return null;
  }

  up(t: number, id: number, x: number, y: number): Gesture | null {
    const f = this.fingers.get(id);
    if (!f) return null;
    f.x = x;
    f.y = y;
    if (Math.hypot(x - f.startX, y - f.startY) > TAP_SLOP) this.moved = true;
    this.fingers.delete(id);
    this.relock();
    if (this.fingers.size > 0) return null;
    const tap = !this.moved && t - this.started <= TAP_MS;
    if (!tap) {
      this.lastTap = null;
      return null;
    }
    const fingers = this.most;
    const at = { x: f.startX, y: f.startY };
    let double = false;
    if (fingers === 1) {
      const p = this.lastTap;
      double =
        p !== null &&
        t - p.t <= DOUBLE_TAP_MS &&
        Math.hypot(at.x - p.x, at.y - p.y) <= DOUBLE_TAP_SLOP;
      // A double tap ends the pair: a third tap starts a new one.
      this.lastTap = double ? null : { t, ...at };
    } else {
      this.lastTap = null;
    }
    return { kind: "tap", ...at, fingers, double };
  }

  /** The system took the pointer: forget every finger, no tap. */
  cancel(id: number): Gesture | null {
    // Capture also ends after every lift: a finger already up is no cancel.
    if (!this.fingers.delete(id)) return null;
    this.moved = true;
    this.lastTap = null;
    this.relock();
    return null;
  }

  /** The finger count changed: two fingers start a new lock. */
  private relock(): void {
    this.mode = "none";
    this.last = null;
    const two = [...this.fingers.values()];
    this.base = two.length === 2 ? pairOf(two[0], two[1]) : null;
  }

  private drag(f: Finger): Gesture | null {
    if (!this.moved) return null;
    // The first record covers the slop the finger crossed.
    const from = this.last ?? { x: f.startX, y: f.startY };
    this.last = { x: f.x, y: f.y };
    const dx = f.x - from.x;
    const dy = f.y - from.y;
    if (dx === 0 && dy === 0) return null;
    return { kind: "gesturePan", x: f.x, y: f.y, dx, dy };
  }

  private pair(): Gesture | null {
    const base = this.base;
    if (!base) return null;
    const [a, b] = [...this.fingers.values()];
    const now = pairOf(a, b);
    if (this.mode === "none") this.mode = this.lock(base, now, a, b);
    let g: Gesture | null = null;
    switch (this.mode) {
      case "pinch":
        if (base.dist > 0 && now.dist > 0) {
          g = { kind: "gesturePinch", x: now.x, y: now.y, scale: now.dist / base.dist };
        }
        break;
      case "twist":
        g = { kind: "gestureTwist", x: now.x, y: now.y, radians: turn(now.angle, base.angle) };
        break;
      case "tilt":
        g = { kind: "gestureTilt", x: now.x, y: now.y, dy: now.y - base.y };
        break;
      case "none":
        return null;
    }
    this.base = now;
    return g;
  }

  /** Which gesture two fingers have started, if any yet. */
  private lock(base: Pair, now: Pair, a: Finger, b: Finger): Mode {
    const ratio = base.dist > 0 && now.dist > 0 ? now.dist / base.dist : 1;
    const spread = Math.max(ratio, 1 / ratio);
    const twist = Math.abs(turn(now.angle, base.angle));
    const ady = a.y - a.startY;
    const bdy = b.y - b.startY;
    const together =
      Math.sign(ady) === Math.sign(bdy) &&
      Math.min(Math.abs(ady), Math.abs(bdy)) >= TILT_START &&
      Math.abs(now.x - base.x) < Math.abs(now.y - base.y);
    // Steady spread and angle with both fingers moving up or down: tilt.
    if (together && spread < PINCH_START && twist < TWIST_START) return "tilt";
    if (spread >= PINCH_START) return "pinch";
    if (twist >= TWIST_START) return "twist";
    return "none";
  }
}

/**
 * A Ctrl wheel this long (ms) after the last WebKit gesture event still
 * counts as part of that gesture, in case `gestureend` never comes.
 */
export const WEBKIT_GESTURE_HOLD_MS = 250;

/**
 * WebKit's `gesturestart`, `gesturechange` and `gestureend` on macOS. Each
 * `gesturechange` gives `scale` (the fingers' spread since the gesture
 * started, 1 at the start) and `rotation` (degrees since the start,
 * clockwise). Like two touch fingers, the gesture locks to a pinch or a
 * twist once its threshold is passed, and each event gives at most one
 * record: pinches carry the scale and twists the turn since the last
 * record, so the first covers what the threshold held back.
 */
export class WebKitGesture {
  private mode: "none" | "pinch" | "twist" = "none";
  private lastScale = 1;
  private lastDeg = 0;
  /** Time of the last event of a gesture in progress, or null. */
  private at: number | null = null;

  start(t: number): void {
    this.mode = "none";
    this.lastScale = 1;
    this.lastDeg = 0;
    this.at = t;
  }

  change(t: number, x: number, y: number, scale: number, rotationDeg: number): Gesture | null {
    this.at = t;
    const s = Number.isFinite(scale) && scale > 0 ? scale : this.lastScale;
    const r = Number.isFinite(rotationDeg) ? rotationDeg : this.lastDeg;
    if (this.mode === "none") {
      const ratio = s / this.lastScale;
      const twist = (Math.abs(r - this.lastDeg) * Math.PI) / 180;
      if (Math.max(ratio, 1 / ratio) >= PINCH_START) this.mode = "pinch";
      else if (twist >= TWIST_START) this.mode = "twist";
      else return null;
    }
    if (this.mode === "pinch") {
      const ratio = s / this.lastScale;
      this.lastScale = s;
      return ratio === 1 ? null : { kind: "gesturePinch", x, y, scale: ratio };
    }
    const radians = ((r - this.lastDeg) * Math.PI) / 180;
    this.lastDeg = r;
    return radians === 0 ? null : { kind: "gestureTwist", x, y, radians };
  }

  /** The gesture ended: forget it, so the next one starts clean. */
  end(): void {
    this.mode = "none";
    this.lastScale = 1;
    this.lastDeg = 0;
    this.at = null;
  }

  /**
   * Whether a wheel at `t` read as `pinch` should be dropped: a WebKit
   * gesture is in progress and zooms (not locked to a twist), one source
   * per gesture.
   */
  dropsWheel(t: number, cls: WheelClassName): boolean {
    // A gesture locked to a twist ignores scale: the wheel zooms instead.
    if (cls !== "pinch" || this.mode === "twist") return false;
    if (this.at === null || t - this.at > WEBKIT_GESTURE_HOLD_MS) return false;
    // The pinch's wheels keep the hold, so fingers resting mid-pinch do
    // not let a wheel through.
    this.at = t;
    return true;
  }
}
