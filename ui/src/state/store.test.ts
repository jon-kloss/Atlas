import test from "node:test";
import assert from "node:assert/strict";
import { connect, createAtlasStore, setLocal } from "./store.ts";
import { createApi, type Api } from "../api/client.ts";
import { createMockBackend } from "../api/mock/index.ts";
import { ApiFailure } from "../api/backend.ts";
import type { Envelope, Snapshot } from "../api/bindings.ts";

const now = (run: () => void) => run();
const tick = () => new Promise((r) => setTimeout(r, 0));

test("connect seeds the mirror and applies the scenario's events", async () => {
  const store = createAtlasStore();
  await connect(createApi(createMockBackend("small", now)), store);
  const { mirror, connection } = store.getState();
  assert.equal(connection, "live");
  assert.equal(mirror?.seq, 7);
  assert.equal(mirror?.lens, "size");
});

test("connect is idempotent per store (StrictMode runs effects twice)", async () => {
  let subscribes = 0;
  const backend = createMockBackend("small", now);
  const api = createApi({ ...backend, subscribe: (cb) => (subscribes++, backend.subscribe(cb)) });
  const store = createAtlasStore();
  const a = connect(api, store);
  const b = connect(api, store);
  assert.equal(a, b);
  await a;
  assert.equal(subscribes, 1);
});

test("a command changes the store only through the event that comes back", async () => {
  const api = createApi(createMockBackend("small", now));
  const store = createAtlasStore();
  await connect(api, store);
  const before = store.getState().mirror;
  await api.setMode("2d");
  assert.equal(store.getState().mirror?.mode, "2d");
  assert.equal(store.getState().mirror?.seq, (before?.seq ?? 0) + 1);
  // The same value again: no event, the store does not change.
  const same = store.getState();
  await api.setMode("2d");
  assert.equal(store.getState(), same);
});

test("two webviews (two stores) converge on the same snapshot", async () => {
  const backend = createMockBackend("small", now);
  const rail = createAtlasStore();
  const inspector = createAtlasStore();
  await connect(createApi(backend), rail);
  const api = createApi(backend);
  await api.setLens("structure");
  await api.select("0000000000000002");
  // The second webview arrives late.
  await connect(createApi(backend), inspector);
  await api.setTheme("blueprint");
  await api.clearSelection();
  await api.select("0000000000000001");
  const truth = await api.getSnapshot();
  assert.deepEqual(rail.getState().mirror, truth);
  assert.deepEqual(inspector.getState().mirror, truth);
  assert.equal(truth.selection?.name, "main.rs");
});

test("select refuses an unknown node and nothing changes", async () => {
  const api = createApi(createMockBackend("small", now));
  const store = createAtlasStore();
  await connect(api, store);
  const before = store.getState();
  await assert.rejects(api.select("00000000000000ff"), (e: unknown) => e instanceof ApiFailure && e.error.code === "notFound");
  assert.equal(store.getState(), before);
});

test("envelopes that arrive before the snapshot resolves are kept", async () => {
  const snapshot: Snapshot = { ...(await createMockBackend("small").getSnapshot()), seq: 10 };
  const api = createApi({
    ...createMockBackend("small"),
    async subscribe(cb) {
      cb({ seq: 9, event: { type: "themeChanged", theme: "blueprint" } } as Envelope); // in the snapshot
      cb({ seq: 11, event: { type: "modeChanged", mode: "2d" } });
      return snapshot;
    },
  });
  const store = createAtlasStore();
  await connect(api, store);
  const mirror = store.getState().mirror;
  assert.equal(mirror?.seq, 11);
  assert.equal(mirror?.mode, "2d");
  assert.equal(mirror?.theme, "night");
});

test("a failed subscribe is retried with a growing wait", async () => {
  const waits: number[] = [];
  let calls = 0;
  const backend = createMockBackend("small", now);
  const api: Api = createApi({
    ...backend,
    async subscribe(cb) {
      calls += 1;
      if (calls < 3) throw new ApiFailure({ code: "busy", message: "try again" });
      return backend.subscribe(cb);
    },
  });
  const store = createAtlasStore();
  const warn = console.warn;
  console.warn = () => {};
  try {
    await connect(api, store, { retryMs: 100, sleep: async (ms) => void waits.push(ms) });
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(waits, [100, 200]);
  assert.equal(store.getState().connection, "live");
  assert.equal(store.getState().error, null);
});

test("setLocal never touches the mirror", async () => {
  const store = createAtlasStore();
  await connect(createApi(createMockBackend("small", now)), store);
  const mirror = store.getState().mirror;
  setLocal({ shell: { ...store.getState().local.shell, notice: true } }, store);
  assert.equal(store.getState().mirror, mirror);
  assert.equal(store.getState().local.shell.notice, true);
  await tick();
});

test("a permanent API error stops retrying and leaves the store failed", async () => {
  let calls = 0;
  const api = createApi({
    ...createMockBackend("small", now),
    async subscribe() {
      calls += 1;
      throw new ApiFailure({ code: "internal", message: "no event hub" });
    },
  });
  const store = createAtlasStore();
  const error = console.error;
  console.error = () => {};
  try {
    await connect(api, store, { sleep: async () => assert.fail("must not retry") });
  } finally {
    console.error = error;
  }
  assert.equal(calls, 1);
  assert.equal(store.getState().connection, "failed");
  assert.equal(store.getState().error, "internal: no event hub");
});

test("a store that subscribes after a change gets a hello and the current state", async () => {
  const backend = createMockBackend("small", now);
  const api = createApi(backend);
  await api.setMode("2d");
  const seen: Envelope[] = [];
  const snapshot = await backend.subscribe((e) => seen.push(e));
  assert.equal(snapshot.mode, "2d");
  assert.deepEqual(seen, [{ seq: snapshot.seq + 1, event: { type: "hello", seq: snapshot.seq } }]);
  const store = createAtlasStore();
  await connect(api, store);
  assert.deepEqual(store.getState().mirror, await api.getSnapshot());
});
