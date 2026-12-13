import test from "node:test";
import assert from "node:assert/strict";
import {
  canOpenInEditor,
  currentCursor,
  disabledReason,
  editorNotice,
  isOpenKey,
  openNode,
  registerCursorProvider,
} from "./openInEditor.ts";

const key = (over: Partial<Parameters<typeof isOpenKey>[0]> = {}) => ({
  key: "Enter",
  ctrlKey: false,
  metaKey: false,
  altKey: false,
  shiftKey: false,
  ...over,
});

test("Ctrl+Enter and Cmd+Enter open; plain Enter and other chords do not", () => {
  assert.equal(isOpenKey(key({ ctrlKey: true })), true);
  assert.equal(isOpenKey(key({ metaKey: true })), true);
  assert.equal(isOpenKey(key()), false);
  assert.equal(isOpenKey(key({ ctrlKey: true, shiftKey: true })), false);
  assert.equal(isOpenKey(key({ ctrlKey: true, altKey: true })), false);
  assert.equal(isOpenKey(key({ ctrlKey: true, metaKey: true })), false);
  assert.equal(isOpenKey(key({ key: "a", ctrlKey: true })), false);
  assert.equal(isOpenKey(key({ ctrlKey: true, repeat: true })), false);
});

test("only a file or a symbol opens; the reason says why", () => {
  assert.equal(canOpenInEditor({ kind: "file" }), true);
  assert.equal(canOpenInEditor({ kind: "symbol" }), true);
  assert.equal(canOpenInEditor({ kind: "module" }), false);
  assert.equal(canOpenInEditor({ kind: "unit" }), false);
  assert.equal(canOpenInEditor(null), false);
  assert.equal(disabledReason({ kind: "file" }), null);
  assert.match(disabledReason({ kind: "module" }) ?? "", /file or a symbol/);
  assert.match(disabledReason(null) ?? "", /Select a file/);
});

test("openNode passes the node and the cursor, and never throws", async () => {
  const calls: unknown[][] = [];
  const api = {
    async openInEditor(...args: unknown[]) {
      calls.push(args);
    },
  } as never;
  assert.equal(await openNode(api, { id: "0000000000000001", kind: "file" }), true);
  assert.equal(await openNode(api, { id: "0000000000000002", kind: "file" }, { line: 12, column: 5 }), true);
  assert.deepEqual(calls, [
    ["0000000000000001", null, null],
    ["0000000000000002", 12, 5],
  ]);
  // A module is never sent.
  assert.equal(await openNode(api, { id: "0000000000000003", kind: "module" }), false);
  assert.equal(calls.length, 2);
});

test("a failure becomes the notice, with Rust's message when it has one", async () => {
  const failing = (e: unknown) =>
    ({
      async openInEditor() {
        throw e;
      },
    }) as never;
  const node = { id: "0000000000000001", kind: "file" } as const;
  assert.equal(
    await openNode(failing({ error: { code: "refused", message: "Could not open Zed. Is it installed?" } }), node),
    false,
  );
  assert.equal(editorNotice.get(), "Could not open Zed. Is it installed?");
  await openNode(failing(new Error("x")), node);
  assert.match(editorNotice.get() ?? "", /Could not open the editor/);
  // The next try clears the old message first.
  await openNode({ async openInEditor() {} } as never, node);
  assert.equal(editorNotice.get(), null);
});

test("the code panel's cursor is read only while a provider is registered", () => {
  assert.equal(currentCursor(), null);
  const off = registerCursorProvider(() => ({ line: 3, column: 9 }));
  assert.deepEqual(currentCursor(), { line: 3, column: 9 });
  off();
  assert.equal(currentCursor(), null);
});
