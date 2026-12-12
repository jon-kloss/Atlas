import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { chooseBackend } from "./choose.ts";
import { createEnvelopeFilter } from "./subscription.ts";
import { createApi } from "./client.ts";
import { createMockBackend, scenarios } from "./mock/index.ts";
import { ApiFailure } from "./backend.ts";
import type { Envelope } from "./bindings.ts";
import { inShell } from "../shell.ts";

const hello = (seq: number): Envelope => ({ seq, event: { type: "hello", seq } });

test("inside the shell the backend is Tauri, whatever the URL says", () => {
  assert.deepEqual(chooseBackend(true, ""), { kind: "tauri" });
  assert.deepEqual(chooseBackend(true, "?mock=small"), { kind: "tauri" });
});

test("outside the shell the backend is the mock, small by default", () => {
  assert.deepEqual(chooseBackend(false, ""), { kind: "mock", scenario: "small" });
  assert.deepEqual(chooseBackend(false, "?mock="), { kind: "mock", scenario: "small" });
  assert.deepEqual(chooseBackend(false, "?mock=gap"), { kind: "mock", scenario: "gap" });
});

test("inShell follows __TAURI_INTERNALS__ on window", () => {
  const g = globalThis as Record<string, unknown>;
  assert.equal(inShell(), false); // no window under Node
  g.window = {};
  assert.equal(inShell(), false);
  g.window = { __TAURI_INTERNALS__: {} };
  assert.equal(inShell(), true);
  delete g.window;
});

test("the filter drops envelopes at or below the snapshot seq, in order", () => {
  const got: number[] = [];
  const f = createEnvelopeFilter((e) => got.push(e.seq), () => {});
  f.push(hello(3)); // before the snapshot is known: held
  f.push(hello(6));
  f.open(5);
  f.push(hello(5));
  f.push(hello(7));
  assert.deepEqual(got, [6, 7]);
});

test("a gap is reported once", () => {
  const warnings: string[] = [];
  const f = createEnvelopeFilter(() => {}, (m) => warnings.push(m));
  f.open(1);
  f.push(hello(2));
  f.push(hello(5));
  f.push(hello(9));
  assert.equal(warnings.length, 1);
  assert.match(warnings[0], /2 then 5/);
});

test("api.subscribe over the mock: snapshot first, stale dropped", async () => {
  const api = createApi(createMockBackend("small", (run) => run()));
  const got: number[] = [];
  const snapshot = await api.subscribe((e) => got.push(e.seq));
  assert.equal(snapshot.seq, 5);
  assert.deepEqual(got, [6, 7]);
});

test("the gap scenario warns once through the console", async () => {
  const warn = console.warn;
  const warnings: unknown[] = [];
  console.warn = (m: unknown) => void warnings.push(m);
  try {
    const api = createApi(createMockBackend("gap", (run) => run()));
    await api.subscribe(() => {});
    assert.equal(warnings.length, 1);
  } finally {
    console.warn = warn;
  }
});

test("the empty scenario: no repository, only select fails", async () => {
  const api = createApi(createMockBackend("empty", (run) => run()));
  const snapshot = await api.subscribe(() => {});
  assert.equal(snapshot.index.phase, "noRepo");
  assert.equal(snapshot.repo, null);
  await assert.rejects(api.select("0000000000000001"), (e: unknown) => e instanceof ApiFailure && e.error.code === "noRepository");
  await api.setLens("size");
  assert.equal((await api.getSnapshot()).lens, "size");
});

test("an unknown scenario falls back to small", async () => {
  const api = createApi(createMockBackend("nope"));
  assert.deepEqual(await api.getSnapshot(), await createMockBackend("small").getSnapshot());
  // Its subscribe starts from the scenario's snapshot.
  assert.deepEqual(await api.subscribe(() => {}), scenarios.small.snapshot);
});

// Only ui/src/api/ and ui/src/input/ may import @tauri-apps/api.
test("no other file under ui/src imports @tauri-apps/api", () => {
  const root = join(import.meta.dirname, "..");
  const bad: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.(ts|tsx|mjs|js)$/.test(name)) {
        const rel = relative(root, path).split(sep).join("/");
        if (rel.startsWith("api/") || rel.startsWith("input/")) continue;
        if (readFileSync(path, "utf8").includes("@tauri-apps/api")) bad.push(rel);
      }
    }
  };
  walk(root);
  assert.deepEqual(bad, []);
});
