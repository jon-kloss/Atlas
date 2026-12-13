// Run with `pnpm test` (node --test).

import { test } from "node:test";
import assert from "node:assert/strict";
import { Key, keyOf } from "./message.ts";
import { mapTakesTab, stopsDefault } from "./tabRule.ts";

const none = { shiftKey: false, ctrlKey: false, altKey: false, metaKey: false };

test("the first Tab enters the map, the next moves on to the panels", () => {
  assert.equal(mapTakesTab(none, false, false), true);
  // Right after the map took a Tab, even if nothing could be focused.
  assert.equal(mapTakesTab(none, false, true), false);
  // A building already has the focus.
  assert.equal(mapTakesTab(none, true, false), false);
  // Shift+Tab and Tab with a shortcut modifier are never the map's.
  assert.equal(mapTakesTab({ ...none, shiftKey: true }, false, false), false);
  assert.equal(mapTakesTab({ ...none, ctrlKey: true }, false, false), false);
  assert.equal(mapTakesTab({ ...none, altKey: true }, false, false), false);
});

test("Backspace and Alt+arrows never navigate the webview", () => {
  assert.equal(stopsDefault(Key.backspace, none), true);
  assert.equal(stopsDefault(Key.tab, none), true);
  assert.equal(stopsDefault(Key.left, { ...none, altKey: true }), true);
  assert.equal(stopsDefault(Key.right, { ...none, altKey: true }), true);
  assert.equal(stopsDefault(Key.left, none), false);
  assert.equal(stopsDefault(Key.left, { ...none, altKey: true, ctrlKey: true }), false);
  assert.equal(stopsDefault(Key.panLeft, { ...none, altKey: true }), false);
  assert.equal(stopsDefault(Key.left, { ...none, altKey: true, shiftKey: true }), false);
  assert.equal(stopsDefault(Key.enter, none), false);
});

test("the new keys", () => {
  assert.equal(keyOf({ key: "Enter", code: "Enter" }), Key.enter);
  assert.equal(keyOf({ key: "Enter", code: "NumpadEnter" }), Key.enter);
  assert.equal(keyOf({ key: "Backspace", code: "Backspace" }), Key.backspace);
  assert.equal(keyOf({ key: "Escape", code: "Escape" }), Key.escape);
  assert.equal(keyOf({ key: "Tab", code: "Tab" }), Key.tab);
  assert.equal(keyOf({ key: "2", code: "Digit2" }), Key.toggle2d);
  assert.equal(keyOf({ key: "é", code: "Digit2" }), Key.toggle2d); // AZERTY
  assert.equal(keyOf({ key: "2", code: "Numpad2" }), Key.other);
  assert.equal(keyOf({ key: "w", code: "KeyW" }), Key.panUp);
  assert.equal(keyOf({ key: "a", code: "KeyA" }), Key.panLeft);
  assert.equal(keyOf({ key: "s", code: "KeyS" }), Key.panDown);
  assert.equal(keyOf({ key: "d", code: "KeyD" }), Key.panRight);
  assert.equal(keyOf({ key: "ArrowUp", code: "ArrowUp" }), Key.up);
});
