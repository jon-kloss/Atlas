// The map's keys at the input surface (#132): which presses are forwarded,
// which keep their browser meaning, and the Tab rule between the map and the
// panels. The transport is a recorder.
import { afterEach, expect, test } from "vitest";
import { attach } from "./InputSurface";
import { Key, keyOf } from "./message";

interface Sent {
  kind: string;
  key: number;
}

function setup(focused = () => false) {
  document.body.innerHTML = "";
  const surface = document.createElement("div");
  surface.className = "input-surface";
  surface.tabIndex = 0;
  const panel = document.createElement("section");
  panel.setAttribute("data-panel", "");
  const button = document.createElement("button");
  const input = document.createElement("input");
  panel.append(button, input);
  document.body.append(surface, panel);
  const sent: Sent[] = [];
  const fwd = {
    pointer: () => {},
    wheel: () => {},
    gesture: () => {},
    key: (_t: number, kind: "keydown" | "keyup", e: KeyboardEvent) => {
      sent.push({ kind, key: keyOf(e) });
    },
  };
  const undo = attach(surface, fwd, focused);
  return { surface, button, input, sent, undo };
}

/** Presses `key` on `target`; returns whether the default was prevented. */
function press(target: EventTarget, key: string, code: string, init: KeyboardEventInit = {}) {
  const down = new KeyboardEvent("keydown", { key, code, bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(down);
  target.dispatchEvent(new KeyboardEvent("keyup", { key, code, bubbles: true, ...init }));
  return down.defaultPrevented;
}

let undo = () => {};
afterEach(() => undo());

test("the first Tab on the surface enters the map; the next is the browser's", () => {
  const s = setup();
  undo = s.undo;
  s.surface.focus();
  expect(press(s.surface, "Tab", "Tab")).toBe(true);
  expect(s.sent).toEqual([
    { kind: "keydown", key: Key.tab },
    { kind: "keyup", key: Key.tab },
  ]);
  // Nothing got focused (an empty map): the second Tab still moves on.
  expect(press(s.surface, "Tab", "Tab")).toBe(false);
  expect(s.sent.length).toBe(2);
  // Another key in between: the next Tab enters again.
  press(s.surface, "ArrowUp", "ArrowUp");
  expect(press(s.surface, "Tab", "Tab")).toBe(true);
  // Shift+Tab is always the browser's.
  const n = s.sent.length;
  expect(press(s.surface, "Tab", "Tab", { shiftKey: true })).toBe(false);
  expect(s.sent.length).toBe(n);
});

test("with a building focused, Tab moves on to the panels", () => {
  const s = setup(() => true);
  undo = s.undo;
  expect(press(s.surface, "Tab", "Tab")).toBe(false);
  expect(s.sent).toEqual([]);
  // Arrows, Enter and Esc go to the map.
  press(s.surface, "ArrowRight", "ArrowRight");
  press(s.surface, "Enter", "Enter");
  press(s.surface, "Escape", "Escape");
  expect(s.sent.filter((e) => e.kind === "keydown").map((e) => e.key)).toEqual([
    Key.right,
    Key.enter,
    Key.escape,
  ]);
});

test("a Tab with nothing focused puts DOM focus on the surface", () => {
  const s = setup();
  undo = s.undo;
  (document.activeElement as HTMLElement | null)?.blur();
  expect(press(document.body, "Tab", "Tab")).toBe(true);
  expect(document.activeElement).toBe(s.surface);
});

test("Backspace and Alt+arrows on the map never navigate the webview", () => {
  const s = setup();
  undo = s.undo;
  expect(press(s.surface, "Backspace", "Backspace")).toBe(true);
  expect(press(s.surface, "ArrowLeft", "ArrowLeft", { altKey: true })).toBe(true);
  expect(press(s.surface, "ArrowRight", "ArrowRight", { altKey: true })).toBe(true);
  expect(press(s.surface, "ArrowLeft", "ArrowLeft")).toBe(false);
  expect(press(s.surface, "2", "Digit2")).toBe(false);
  expect(s.sent.filter((e) => e.kind === "keydown").map((e) => e.key)).toEqual([
    Key.backspace,
    Key.left,
    Key.right,
    Key.left,
    Key.toggle2d,
  ]);
});

test("keys typed in a panel never reach the map", () => {
  const s = setup();
  undo = s.undo;
  s.input.focus();
  for (const [key, code] of [
    ["2", "Digit2"],
    ["Backspace", "Backspace"],
    ["Enter", "Enter"],
    ["Escape", "Escape"],
    ["Tab", "Tab"],
    ["ArrowLeft", "ArrowLeft"],
    ["w", "KeyW"],
  ]) {
    // The browser's own meaning stays: the map neither takes nor stops it.
    expect(press(s.input, key!, code!)).toBe(false);
    expect(press(s.button, key!, code!, { altKey: key === "ArrowLeft" })).toBe(false);
  }
  expect(s.sent).toEqual([]);
});
