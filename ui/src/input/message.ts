// The forwarded input record: one DOM event, 40 bytes, little-endian.
// Layout and meaning: crates/atlas-app/src/input/message.rs. Both sides are
// tested against the same bytes in fixture.json.

export const VERSION = 1;
export const LEN = 40;

export const Flag = {
  shift: 1,
  ctrl: 2,
  alt: 4,
  meta: 8,
  repeat: 16,
  synthetic: 32,
} as const;

/** `MouseEvent.button` values the map uses. */
export const BUTTON_PRIMARY = 0;
export const BUTTON_MIDDLE = 1;
export const BUTTON_SECONDARY = 2;
export const BUTTON_BACK = 3;
export const BUTTON_FORWARD = 4;
export const BUTTON_NONE = 255;

export const Kind = {
  pointerdown: 1,
  pointermove: 2,
  pointerup: 3,
  pointercancel: 4,
  wheel: 5,
  keydown: 6,
  keyup: 7,
  pointerleave: 8,
  // Touch gestures the page recognised (#133, gesture.ts).
  gesturePan: 9,
  gesturePinch: 10,
  gestureTwist: 11,
  gestureTilt: 12,
  tap: 13,
} as const;
export type KindName = keyof typeof Kind;

/**
 * A wheel record's `button` byte: how `classifyWheel` read the event
 * (#133). Zoom is "none", so an unclassified wheel zooms as before.
 */
export const WheelClass = {
  zoom: BUTTON_NONE,
  pan: 0,
  pinch: 1,
} as const;
export type WheelClassName = keyof typeof WheelClass;

export const TransportId = {
  invoke: 0,
  "post-message": 1,
  websocket: 2,
} as const;
export type TransportName = keyof typeof TransportId;

/**
 * The keys the map reacts to (SDD 17.2); everything else is 0. The arrows
 * (`up` to `right`) pan, or move the keyboard focus once a building has it;
 * W A S D (`panUp` to `panRight`) always pan (#132).
 */
export const Key = {
  other: 0,
  up: 1,
  down: 2,
  left: 3,
  right: 4,
  zoomIn: 5,
  zoomOut: 6,
  rotateLeft: 7,
  rotateRight: 8,
  tiltUp: 9,
  tiltDown: 10,
  home: 11,
  enter: 12,
  backspace: 13,
  escape: 14,
  tab: 15,
  toggle2d: 16,
  panUp: 17,
  panDown: 18,
  panLeft: 19,
  panRight: 20,
} as const;

export interface InputRecord {
  kind: KindName;
  button: number;
  buttons: number;
  flags: number;
  transport: number;
  key: number;
  seq: number;
  x: number;
  y: number;
  dx: number;
  dy: number;
  /** A pinch's scale, a twist's radians, 1 for a double tap; else 0. */
  value: number;
  /** Page clock when the handler started, ms. */
  tJs: number;
}

/**
 * Maps a keyboard event to a map key. Arrows, + and -, Home, Enter,
 * Backspace, Escape and Tab by the key, W A S D, Q E, R F and 2 by their
 * position (`code`), so they work on any layout.
 */
export function keyOf(e: { key: string; code: string }): number {
  switch (e.key) {
    case "ArrowUp":
      return Key.up;
    case "ArrowDown":
      return Key.down;
    case "ArrowLeft":
      return Key.left;
    case "ArrowRight":
      return Key.right;
    case "+":
    case "=":
      return Key.zoomIn;
    case "-":
    case "_":
      return Key.zoomOut;
    case "Home":
      return Key.home;
    case "Enter":
      return Key.enter;
    case "Backspace":
      return Key.backspace;
    case "Escape":
      return Key.escape;
    case "Tab":
      return Key.tab;
  }
  switch (e.code) {
    case "KeyW":
      return Key.panUp;
    case "KeyS":
      return Key.panDown;
    case "KeyA":
      return Key.panLeft;
    case "KeyD":
      return Key.panRight;
    case "Digit2":
      return Key.toggle2d;
    case "NumpadEnter":
      return Key.enter;
    case "NumpadAdd":
      return Key.zoomIn;
    case "NumpadSubtract":
      return Key.zoomOut;
    case "KeyQ":
      return Key.rotateLeft;
    case "KeyE":
      return Key.rotateRight;
    case "KeyR":
      return Key.tiltUp;
    case "KeyF":
      return Key.tiltDown;
  }
  return Key.other;
}

export function encode(r: InputRecord, out: Uint8Array = new Uint8Array(LEN)): Uint8Array {
  const v = new DataView(out.buffer, out.byteOffset, LEN);
  v.setUint8(0, VERSION);
  v.setUint8(1, Kind[r.kind]);
  v.setUint8(2, r.button & 0xff);
  v.setUint8(3, r.buttons & 0xff);
  v.setUint8(4, r.flags & 0xff);
  v.setUint8(5, r.transport & 0xff);
  v.setUint16(6, r.key, true);
  v.setUint32(8, r.seq >>> 0, true);
  v.setFloat32(12, r.x, true);
  v.setFloat32(16, r.y, true);
  v.setFloat32(20, r.dx, true);
  v.setFloat32(24, r.dy, true);
  v.setFloat32(28, r.value, true);
  v.setFloat64(32, r.tJs, true);
  return out;
}

/** Report grouping of a record kind (decision 0006: pointer, wheel, key). */
export function eventKind(kind: KindName): "pointer" | "wheel" | "key" {
  if (kind === "wheel") return "wheel";
  if (kind === "keydown" || kind === "keyup") return "key";
  // Gestures come from touch pointers or WebKit's pointer gestures.
  return "pointer";
}
