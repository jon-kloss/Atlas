// Unsaved state (#144): a tab is unsaved while its document differs from the
// one last read or written, so undoing back to it makes the tab clean, and a
// save in flight marks clean only the text it sent.

import { test } from "node:test";
import assert from "node:assert/strict";
import { EditorState, Text, type Transaction } from "@codemirror/state";
import { history, redo, undo } from "@codemirror/commands";
import { isDirty } from "./dirty.ts";

function editor(doc: string) {
  let state = EditorState.create({ doc, extensions: [history({ newGroupDelay: 0 }), EditorState.lineSeparator.of("\n")] });
  const dispatch = (tr: Transaction) => void (state = tr.state);
  return {
    get state() {
      return state;
    },
    type(at: number, text: string) {
      dispatch(state.update({ changes: { from: at, insert: text }, userEvent: "input.type" }));
    },
    undo: () => undo({ state, dispatch }),
    redo: () => redo({ state, dispatch }),
  };
}

test("typing makes a tab unsaved; undo back makes it clean; redo unsaved again", () => {
  const e = editor("fn a() {}\n");
  const saved = e.state.doc;
  assert.equal(isDirty(e.state.doc, saved), false);
  e.type(0, "x");
  assert.equal(isDirty(e.state.doc, saved), true);
  assert.equal(e.undo(), true);
  assert.equal(isDirty(e.state.doc, saved), false);
  e.redo();
  assert.equal(isDirty(e.state.doc, saved), true);
});

test("the same text typed back is clean; equal length different text is not", () => {
  const saved = Text.of(["ab", ""]);
  assert.equal(isDirty(Text.of(["ba", ""]), saved), true);
  assert.equal(isDirty(Text.of(["ab", ""]), saved), false);
});

test("a save in flight: the sent text becomes the saved one, later typing stays unsaved", () => {
  const e = editor("a\n");
  e.type(1, "b");
  const sent = e.state.doc; // what save() sends
  e.type(2, "c"); // typed while the save is on its way
  // The save answers `saved`: `saved` is the document that was sent.
  assert.equal(isDirty(e.state.doc, sent), true);
  e.undo();
  assert.equal(isDirty(e.state.doc, sent), false);
});

test("nothing on disk (deleted, keep mine): every text is unsaved", () => {
  assert.equal(isDirty(Text.of([""]), null), true);
});
