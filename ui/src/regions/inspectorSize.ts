// Sizes of the window layout (SDD 17.1, 17.6). Pure, so Node tests cover the
// geometry that happy-dom cannot lay out. Kept free of non-erasable
// TypeScript syntax so Node's test runner can load it directly.

/** The inspector's width when the window opens, in CSS pixels (SDD 17.1). */
export const DEFAULT_WIDTH = 420;
/** The narrowest the inspector can be dragged (assumed: SDD gives no minimum). */
export const MIN_WIDTH = 320;
/** Below this window width the inspector overlays the map (SDD 17.6). */
export const OVERLAY_BELOW = 1200;
/** The smallest window (SDD 17.6); also `minWidth` and `minHeight` in tauri.conf.json. */
export const MIN_WINDOW = { width: 1024, height: 640 } as const;
/** One arrow key press on the resize handle, and with Shift. */
export const KEY_STEP = 16;
export const KEY_STEP_BIG = 64;

/** Whether `windowWidth` is too narrow for the map to have a working area beside the inspector. */
export function overlaysMap(windowWidth: number): boolean {
  return windowWidth < OVERLAY_BELOW;
}

/** The widest the inspector can be: half the window (SDD 13.1), never under the minimum. */
export function maxWidth(windowWidth: number): number {
  return Math.max(MIN_WIDTH, Math.floor(finite(windowWidth, 0) / 2));
}

/** `px` as a whole number between the minimum and half the window. */
export function clampWidth(px: number, windowWidth: number): number {
  const wanted = Math.round(finite(px, DEFAULT_WIDTH));
  return Math.min(maxWidth(windowWidth), Math.max(MIN_WIDTH, wanted));
}

export interface Insets {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

export const NO_INSETS: Insets = { left: 0, top: 0, right: 0, bottom: 0 };

/**
 * What the map must treat as covered (SDD 17.6). At 1200 px and wider the
 * expanded inspector's width; below that, or when it is collapsed, nothing:
 * the panel then floats over the map like any other.
 */
export function mapInsets(windowWidth: number, inspectorWidth: number, collapsed: boolean): Insets {
  if (collapsed || overlaysMap(windowWidth)) return { ...NO_INSETS };
  return { ...NO_INSETS, right: clampWidth(inspectorWidth, windowWidth) };
}

export function sameInsets(a: Insets, b: Insets): boolean {
  return a.left === b.left && a.top === b.top && a.right === b.right && a.bottom === b.bottom;
}

/** The width a drag to pointer position `clientX` gives (the handle is on the left edge). */
export function widthFromPointer(clientX: number, windowWidth: number): number {
  return clampWidth(windowWidth - clientX, windowWidth);
}

/**
 * The width a drag gives when the frame moves with it (docked layout, #128):
 * the width at the start plus how far left the pointer went, in screen
 * pixels.
 */
export function widthFromDrag(
  startWidth: number,
  startScreenX: number,
  screenX: number,
  windowWidth: number,
): number {
  return clampWidth(finite(startWidth, DEFAULT_WIDTH) + finite(startScreenX, 0) - finite(screenX, 0), windowWidth);
}

/** The width after a key on the handle, or null when the key is not one of its keys. */
export function widthAfterKey(
  key: string,
  shift: boolean,
  width: number,
  windowWidth: number,
): number | null {
  const step = shift ? KEY_STEP_BIG : KEY_STEP;
  switch (key) {
    case "ArrowLeft":
      return clampWidth(width + step, windowWidth);
    case "ArrowRight":
      return clampWidth(width - step, windowWidth);
    case "Home":
      return MIN_WIDTH;
    case "End":
      return maxWidth(windowWidth);
    default:
      return null;
  }
}

function finite(n: number, fallback: number): number {
  return Number.isFinite(n) ? n : fallback;
}

/**
 * Sends the latest value at most once per animation frame, and always sends
 * the last value (a drag ends on a value that was set between frames).
 * `request` is `requestAnimationFrame`; `send` gets only values that differ
 * from the one sent before.
 */
export function createFrameSender<T>(
  send: (value: T) => void,
  same: (a: T, b: T) => boolean,
  request: (run: () => void) => unknown,
): (value: T) => void {
  let sent: T | undefined;
  let latest: T | undefined;
  let queued = false;
  const flush = () => {
    queued = false;
    if (latest === undefined) return;
    const value = latest;
    if (sent !== undefined && same(sent, value)) return;
    sent = value;
    send(value);
  };
  return (value) => {
    latest = value;
    if (queued) return;
    queued = true;
    request(flush);
  };
}
