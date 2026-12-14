// The mock's highlight set (#348): counts as Rust words them, marks inside
// the mock districts, clear, and the scenario that opens lit.
import test from "node:test";
import assert from "node:assert/strict";
import { createMockBackend } from "./index.ts";
import { HIGHLIGHT_NODES, SMALL_NODES } from "./fixture.ts";
import { mockLight, mockMarks } from "./highlight.ts";
import { mockRects } from "./minimap.ts";
import { ApiFailure } from "../backend.ts";
import type { Envelope } from "../bindings.ts";

const code = (c: string) => (e: unknown) => e instanceof ApiFailure && e.error.code === c;
const ids = (n: number) => HIGHLIGHT_NODES.slice(0, n).map((f) => f.id);

test("lit counts known files once; districts are distinct; the rest are not on the map", () => {
  const lit = mockLight("x", [...ids(4), ids(4)[0], "00000000000fffff", "0000000000000010"], HIGHLIGHT_NODES, 3, 7);
  assert.deepEqual(lit.highlight, { label: "x", lit: 4, districts: 3, notOnMap: 2, generation: 7 });
  assert.deepEqual(lit.files, ids(4));
  // One district only.
  assert.equal(mockLight("x", [ids(4)[0], ids(4)[3]], HIGHLIGHT_NODES, 3, 1).highlight.districts, 1);
});

test("each lit file is a kind-2 square inside its district's rectangle", () => {
  const city = mockRects(3, 0);
  const marks = mockMarks(ids(12), HIGHLIGHT_NODES, 3, 4);
  assert.equal(marks.meta.count, 12);
  assert.equal(marks.meta.generation, 4);
  assert.equal(marks.meta.simplified, false);
  assert.deepEqual(marks.meta.bounds, city.meta.bounds);
  for (let i = 0; i < 12; i++) {
    const d = i % 3;
    assert.equal(marks.kind[i], 2);
    assert.ok(marks.x[i] >= city.x[d] && marks.x[i] + marks.w[i] <= city.x[d] + city.w[d], `x of ${i}`);
    assert.ok(marks.y[i] >= city.y[d] && marks.y[i] + marks.h[i] <= city.y[d] + city.h[d], `y of ${i}`);
  }
  // No two squares overlap.
  const keys = new Set(Array.from(marks.x, (x, i) => `${x},${marks.y[i]}`));
  assert.equal(keys.size, 12);
});

test("above the cap the marks are a kind-3 row per district with its share in thousandths", () => {
  const marks = mockMarks(ids(12), HIGHLIGHT_NODES, 3, 1, 5);
  assert.equal(marks.meta.simplified, true);
  assert.deepEqual(Array.from(marks.kind), [3, 3, 3]);
  // 18 files over 3 districts: 6 each, 4 of them lit.
  assert.deepEqual(Array.from(marks.category), [667, 667, 667]);
});

test("setHighlight publishes highlightChanged with a rising generation; clear drops it", async () => {
  const api = createMockBackend("small", (run) => run());
  const events: Envelope[] = [];
  await api.subscribe((e) => events.push(e));
  await assert.rejects(api.getHighlightMarks(), code("notFound"));
  await api.setHighlight("Search: main", [SMALL_NODES[0].id, SMALL_NODES[2].id, "00000000000fffff"]);
  const first = (await api.getSnapshot()).highlight;
  assert.deepEqual(first, { label: "Search: main", lit: 2, districts: 2, notOnMap: 1, generation: 1 });
  assert.equal(events.at(-1)?.event.type, "highlightChanged");
  assert.equal((await api.getHighlightMarks()).meta.count, 2);
  await api.setHighlight("again", [SMALL_NODES[1].id]);
  const second = (await api.getSnapshot()).highlight;
  assert.equal(second?.generation, 2);
  assert.equal((await api.getHighlightMarks()).meta.generation, 2);
  await api.clearHighlight();
  assert.equal((await api.getSnapshot()).highlight, null);
  await assert.rejects(api.getHighlightMarks(), code("notFound"));
  // Clearing again changes nothing and sends nothing.
  const count = events.length;
  await api.clearHighlight();
  assert.equal(events.length, count);
});

test("with no repository setHighlight is refused", async () => {
  const api = createMockBackend("empty", (run) => run());
  await assert.rejects(api.setHighlight("x", []), code("noRepository"));
});

test("the highlight scenario opens lit: a dozen files over three districts", async () => {
  const api = createMockBackend("highlight", (run) => run());
  const snapshot = await api.subscribe(() => {});
  assert.deepEqual(snapshot.highlight, {
    label: "Search: database (topic)",
    lit: 12,
    districts: 3,
    notOnMap: 1,
    generation: 1,
  });
  const marks = await api.getHighlightMarks();
  assert.equal(marks.meta.count, 12);
  assert.equal(marks.meta.generation, 1);
});
