// The mock backend's recent-repository commands (#137) follow Rust's rules:
// newest first, at most ten, ids that stay, a gone folder refused.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockBackend, scenarios } from "./index.ts";
import { ApiFailure } from "../backend.ts";
import type { Envelope } from "../bindings.ts";

const code = (c: string) => (e: unknown) => e instanceof ApiFailure && e.error.code === c;

test("the first scenario lists three, one of them missing", async () => {
  const b = createMockBackend("first", (run) => run());
  const list = await b.listRecent();
  assert.equal(list.length, 3);
  assert.equal(list.filter((r) => !r.exists).length, 1);
  // No path field: the page gets a name and a path for people.
  assert.deepEqual(Object.keys(list[0]).sort(), ["displayPath", "exists", "id", "name"]);
});

test("a folder that is gone is refused, an unknown id is not found", async () => {
  const b = createMockBackend("first", (run) => run());
  const missing = (await b.listRecent()).find((r) => !r.exists)!;
  await assert.rejects(b.openRecent(missing.id), code("refused"));
  await assert.rejects(b.openRecent(999), code("notFound"));
  await assert.rejects(b.forgetRecent(999), code("notFound"));
});

test("opening one opens it, and it is first on the list afterwards", async () => {
  const b = createMockBackend("first", (run) => run());
  const seen: Envelope[] = [];
  await b.subscribe((e) => seen.push(e));
  const second = (await b.listRecent())[1];
  await b.openRecent(second.id);
  assert.equal((await b.getSnapshot()).repo?.name, second.name);
  assert.equal((await b.listRecent())[0].id, second.id);
  assert.ok(seen.some((e) => e.event.type === "repoChanged"));
  // One repository per window, as in Rust.
  await assert.rejects(b.openRepository("~/other"), code("refused"));
});

test("forgetting removes the entry and nothing else", async () => {
  const b = createMockBackend("first", (run) => run());
  const [a, ...rest] = await b.listRecent();
  await b.forgetRecent(a.id);
  assert.deepEqual(await b.listRecent(), rest);
  assert.equal((await b.getSnapshot()).repo, null);
});

test("the list holds ten at most, newest first", async () => {
  const recent = Array.from({ length: 10 }, (_, i) => ({
    id: i + 1,
    name: `r${i}`,
    displayPath: `~/r${i}`,
    exists: true,
  }));
  const b = createMockBackend({ ...scenarios.emptyrepo, recent }, (run) => run());
  await b.openRepository("~/new");
  const list = await b.listRecent();
  assert.equal(list.length, 10);
  assert.equal(list[0].displayPath, "~/new");
  assert.equal(list[9].displayPath, "~/r8", "the oldest fell off");
});

test("an empty repository is replaced by an open; one with files is not", async () => {
  const empty = createMockBackend("emptyrepo", (run) => run());
  await empty.openRepository("~/src/real");
  assert.equal((await empty.getSnapshot()).repo?.name, "real");
  const full = createMockBackend("small", (run) => run());
  await assert.rejects(full.openRepository("~/src/real"), code("refused"));
});

test("a drag and a refused drop reach the store as one event each", async () => {
  const b = createMockBackend("first", (run) => run());
  const seen: Envelope[] = [];
  await b.subscribe((e) => seen.push(e));
  b.simulateDrop({ hover: true });
  b.simulateDrop({ hover: false, notice: "several" });
  b.simulateDrop({ notice: "several" });
  const drops = seen.flatMap((e) => (e.event.type === "dropChanged" ? [e.event.drop] : []));
  assert.deepEqual(
    drops.map((d) => [d.hover, d.notice ?? null, d.noticeCount]),
    [
      [true, null, 0],
      [false, "several", 1],
      [false, "several", 2],
    ],
  );
});
