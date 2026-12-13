// The mock backend's file commands (#142) follow Rust's rules.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockBackend, scenarios } from "./index.ts";
import { mockHash, mockText } from "./files.ts";
import { ApiFailure } from "../backend.ts";
import type { Envelope } from "../bindings.ts";

const main = scenarios.small.nodes[0];

test("read, stat and save with a fresh and a stale hash", async () => {
  const b = createMockBackend("small", (run) => run());
  const f = await b.readFile(main.id);
  assert.equal(f.text, mockText(main));
  assert.equal(f.meta.diskHash, mockHash(f.text!));
  assert.deepEqual(await b.statFile(main.id), f.meta);
  assert.deepEqual(await b.saveFile(main.id, "0".repeat(64), "x"), {
    type: "conflict",
    diskHash: f.meta.diskHash,
  });
  const saved = await b.saveFile(main.id, f.meta.diskHash, "edited\n");
  assert.deepEqual(saved, { type: "saved", diskHash: mockHash("edited\n") });
  assert.equal((await b.readFile(main.id)).text, "edited\n");
  await assert.rejects(b.readFile("00000000000000ff"), (e: unknown) => e instanceof ApiFailure && e.error.code === "notFound");
});

test("only changes to open files that are not our own saves publish", async () => {
  const b = createMockBackend("small", (run) => run());
  const seen: Envelope[] = [];
  await b.subscribe((e) => seen.push(e));
  const disk = () => seen.filter((e) => e.event.type === "fileChangedOnDisk").map((e) => e.event);
  b.simulateDiskChange(main.id, "not open\n");
  assert.equal(disk().length, 0);
  const f = await b.openFile(main.id);
  await b.saveFile(main.id, f.meta.diskHash, "mine\n");
  assert.equal(disk().length, 0);
  b.simulateDiskChange(main.id, "theirs\n");
  b.simulateDiskChange(main.id, "theirs\n");
  b.simulateDiskChange(main.id, null);
  assert.deepEqual(disk(), [
    { type: "fileChangedOnDisk", diskChange: { generation: 1, node: main.id, diskHash: mockHash("theirs\n"), deleted: false } },
    { type: "fileChangedOnDisk", diskChange: { generation: 2, node: main.id, diskHash: null, deleted: true } },
  ]);
  // Saving the deleted file again: `null` expected hash.
  assert.equal((await b.saveFile(main.id, null, "back\n")).type, "saved");
  await b.closeFile(main.id);
  b.simulateDiskChange(main.id, "closed\n");
  assert.equal(disk().length, 2);
});

test("no repository: noRepository", async () => {
  const b = createMockBackend("empty", (run) => run());
  await assert.rejects(b.readFile(main.id), (e: unknown) => e instanceof ApiFailure && e.error.code === "noRepository");
});

test("unsaved files and the close handshake follow Rust's rules (#144)", async () => {
  const b = createMockBackend("small", (run) => run());
  const seen: Envelope[] = [];
  await b.subscribe((e) => seen.push(e));
  assert.equal(b.simulateCloseRequest(), true);
  await b.setUnsaved(main.id, true);
  await b.setUnsaved(main.id, true);
  assert.deepEqual((await b.getSnapshot()).unsaved, [main.id]);
  await assert.rejects(b.setUnsaved("00000000000000ff", true), (e: unknown) => e instanceof ApiFailure && e.error.code === "notFound");
  await assert.rejects(b.confirmClose(true), (e: unknown) => e instanceof ApiFailure && e.error.code === "refused");
  assert.equal(b.simulateCloseRequest(), false);
  assert.equal((await b.getSnapshot()).closeRequest, 1);
  await assert.rejects(b.confirmClose(false), (e: unknown) => e instanceof ApiFailure && e.error.code === "refused");
  await b.setUnsaved(main.id, false);
  await b.confirmClose(false);
  assert.equal(b.closedCount(), 1);
  assert.equal(b.simulateCloseRequest(), true);
  const types = seen.map((e) => e.event.type).filter((t) => t === "unsavedChanged" || t === "closeRequested");
  assert.deepEqual(types, ["unsavedChanged", "closeRequested", "unsavedChanged"]);
});
