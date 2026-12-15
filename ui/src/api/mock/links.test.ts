// The mock's connection and tool queries (#423) answer like Rust's, and
// their frames survive the encoder.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockBackend, scenarios } from "./index.ts";
import { ApiFailure } from "../backend.ts";
import { decodeLinks, encodeLinks, type LinksFrame } from "../frame.ts";

const [main, lib, bold] = scenarios.small.nodes;
const code = (c: string) => (e: unknown) => e instanceof ApiFailure && e.error.code === c;

/** The frame after a trip through the encoder and decoder, as the page gets it from Rust. */
function wire(f: LinksFrame): LinksFrame {
  const d = decodeLinks(encodeLinks(f.meta, f.rows));
  assert.ok(d.ok);
  return d.value;
}

test("connections of a file, grouped by direction, kind and confidence", async () => {
  const b = createMockBackend("small", (run) => run());
  const c = wire(await b.getConnections(main.id));
  assert.equal(c.meta.grain, "file");
  assert.deepEqual(
    c.rows.map((r) => [r.id, r.direction, r.edgeKind, r.confidence, r.count]),
    [
      [lib.id, "out", "imports", "resolved", 1],
      [bold.id, "out", "usesType", "possible", 1],
      [lib.id, "in", "calls", "likely", 2],
      [lib.id, "in", "changesWith", "likely", 4],
    ],
  );
  assert.equal(c.meta.summary.query, "connections");
  if (c.meta.summary.query === "connections") {
    assert.equal(c.meta.summary.groups.reduce((n, g) => n + g.nodes, 0), c.rows.length);
  }
  // Names are repository text, passed through as is.
  assert.equal(c.rows[1].name, "<b>not bold</b>.rs");
});

test("sites, blast radius, paths, cycles, unused and hubs", async () => {
  const b = createMockBackend("small", (run) => run());
  const sites = await b.getEdgeSites(lib.id, main.id, "calls");
  assert.deepEqual(sites.rows.map((r) => [r.path, r.line]), [["src/lib.rs", 3], ["src/lib.rs", 7]]);
  const blast = await b.getBlastRadius(lib.id, null, false);
  assert.deepEqual(blast.rows.map((r) => [r.id, r.depth]), [[main.id, 1]]);
  assert.equal(blast.meta.summary.query === "blastRadius" && blast.meta.summary.depth, 2);
  const withPossible = await b.getBlastRadius(bold.id, 2, true);
  assert.deepEqual(withPossible.rows.map((r) => [r.id, r.depth]), [[main.id, 1], [lib.id, 2]]);
  assert.equal((await b.getBlastRadius(bold.id, 2, false)).rows.length, 0);
  const paths = await b.getPathsBetween(lib.id, bold.id, null);
  assert.deepEqual(paths.rows.map((r) => [r.id, r.count]), []);
  assert.equal(paths.meta.summary.query === "paths" && paths.meta.summary.direction, "none");
  const back = await b.getPathsBetween(main.id, lib.id, null);
  assert.deepEqual(back.rows.map((r) => [r.id, r.count]), [[main.id, 0], [lib.id, 1]]);
  assert.deepEqual((await b.getPathsBetween(main.id, lib.id, 0)).rows.length, 2);
  assert.deepEqual(back.rows.map((r) => r.confidence), ["resolved", "resolved"]);
  const viaPossible = await b.getPathsBetween(lib.id, bold.id, null, true);
  assert.equal(viaPossible.meta.summary.query === "paths" && viaPossible.meta.summary.direction, "fromTo");
  assert.equal(viaPossible.meta.includePossible, true);
  assert.deepEqual(viaPossible.rows.map((r) => [r.id, r.confidence]), [[lib.id, "possible"], [main.id, "likely"], [bold.id, "possible"]]);
  const cycles = await b.listCycles(false, false);
  assert.deepEqual(cycles.rows.map((r) => r.id).sort(), [main.id, lib.id].sort());
  assert.deepEqual(cycles.meta.summary.query === "cycles" && cycles.meta.summary.sizes, [2]);
  assert.equal((await b.listUnused(false)).rows.length, 0);
  const unused = wire(await b.listUnused(true));
  assert.deepEqual(unused.rows.map((r) => [r.id, r.level]), [[bold.id, "possiblyUnused"]]);
  assert.match(unused.meta.summary.query === "unused" ? unused.meta.summary.note : "", /provisional/);
  const hubs = await b.listHubs(false);
  assert.deepEqual([hubs.rows.length, hubs.meta.summary.query === "hubs" && hubs.meta.summary.nonTestFiles], [0, 3]);
});

test("no repository, and an unknown node", async () => {
  await assert.rejects(createMockBackend("empty", (run) => run()).listHubs(false), code("noRepository"));
  const b = createMockBackend("small", (run) => run());
  await assert.rejects(b.getConnections("00000000000000ff"), code("notFound"));
  await assert.rejects(b.getBlastRadius("00000000000000ff", 1, false), code("notFound"));
});

test("the mock agrees with itself on districts and legend values (#489)", async () => {
  const empty = createMockBackend("emptyrepo", (run) => run());
  const o = await empty.getRepoOverview();
  assert.equal(o.kind === "repo" ? o.units : -1, 0);
  for (const name of ["updating", "error"]) {
    const b = createMockBackend(name, (run) => run());
    assert.notEqual((await b.listLenses())[0].scale.kind, "none", name);
  }
});
