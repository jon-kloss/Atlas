// The mock backend's navigation (#129): the fake location moves, the
// errors match Rust's, and back and forward work like a browser.
import test from "node:test";
import assert from "node:assert/strict";
import { createMockBackend } from "./index.ts";
import { SMALL_NODES } from "./fixture.ts";
import { ApiFailure } from "../backend.ts";

const code = (c: string) => (e: unknown) => e instanceof ApiFailure && e.error.code === c;

test("flyTo moves the location to the node and its containers", async () => {
  const api = createMockBackend("small", (run) => run());
  await api.flyTo({ node: SMALL_NODES[1].id, level: null });
  const s = await api.getSnapshot();
  assert.equal(s.location.level, "symbols");
  assert.equal(s.location.unit?.name, "small");
  assert.equal(s.location.module?.name, "src");
  assert.equal(s.location.file?.id, SMALL_NODES[1].id);
  assert.deepEqual(s.camera.centre, [20, -20]);
  await api.flyTo({ node: SMALL_NODES[0].id, level: "code" });
  assert.equal((await api.getSnapshot()).location.level, "code");
  await assert.rejects(api.flyTo({ node: "00000000000000ff", level: null }), code("notFound"));
});

test("levels: jump, up, into, fit", async () => {
  const api = createMockBackend("small", (run) => run());
  const level = async () => (await api.getSnapshot()).location.level;
  // Three files: the project opens at Files and never goes coarser (SDD 4.2).
  await api.jumpToLevel("code");
  assert.equal(await level(), "code");
  await api.goUp();
  assert.equal(await level(), "symbols");
  await api.goUp();
  await api.goUp();
  assert.equal(await level(), "files", "nothing above the opening level");
  await api.jumpToLevel("systems");
  assert.equal(await level(), "files", "the nearest level the project has");
  await api.zoomInto(SMALL_NODES[2].id);
  assert.equal(await level(), "symbols");
  await api.zoomInto(SMALL_NODES[2].id);
  assert.equal(await level(), "code");
  await api.fitAll();
  assert.equal(await level(), "files");
});

test("heading and pan move the camera; bad numbers are refused", async () => {
  const api = createMockBackend("small", (run) => run());
  await api.setHeading(0.5);
  assert.equal((await api.getSnapshot()).camera.heading, 0.5);
  await api.panTo([7, -3]);
  assert.deepEqual((await api.getSnapshot()).camera.centre, [7, -3]);
  await assert.rejects(api.setHeading(Number.NaN), code("refused"));
  await assert.rejects(api.panTo([Number.POSITIVE_INFINITY, 0]), code("refused"));
});

test("history goes back and forward like a browser", async () => {
  const api = createMockBackend("small", (run) => run());
  const file = async () => (await api.getSnapshot()).location.file?.id ?? null;
  for (const n of SMALL_NODES) await api.flyTo({ node: n.id, level: null });
  const ids = SMALL_NODES.map((n) => n.id);
  await api.historyBack();
  assert.equal(await file(), ids[1]);
  await api.historyBack();
  assert.equal(await file(), ids[0]);
  await api.historyBack();
  assert.equal(await file(), null, "the start");
  await api.historyBack();
  assert.equal(await file(), null, "nothing behind the start");
  await api.historyForward();
  await api.historyForward();
  assert.equal(await file(), ids[1]);
  // A new place clears the forward list.
  await api.jumpToLevel("code");
  await api.historyForward();
  assert.equal((await api.getSnapshot()).location.level, "code");
});

test("without a repository only fit, heading, pan and history work", async () => {
  const api = createMockBackend("empty", (run) => run());
  await assert.rejects(api.flyTo({ node: SMALL_NODES[0].id, level: null }), code("noRepository"));
  await assert.rejects(api.jumpToLevel("files"), code("noRepository"));
  await assert.rejects(api.goUp(), code("noRepository"));
  await assert.rejects(api.zoomInto(SMALL_NODES[0].id), code("noRepository"));
  await api.fitAll();
  await api.setHeading(1);
  await api.panTo([1, 2]);
  await api.historyBack();
  await api.historyForward();
});
