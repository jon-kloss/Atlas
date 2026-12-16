// The numbers the screen shows twice agree in every mock scenario (#542): the
// status line's file count against the Overview's, and what is lit against
// the totals.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockBackend, scenarios } from "./index.ts";

const settled = (name: string) => createMockBackend(name, (run) => run());

/** Scenarios that model a search index with no file nodes of their own: the Overview has no files to count. */
const NO_FILE_NODES = new Set(["search", "text-not-ready"]);

test("the status file count is the Overview's file count in every scenario with a ready index", async () => {
  for (const name of Object.keys(scenarios)) {
    const b = settled(name);
    const snap = await b.getSnapshot();
    if (snap.repo == null) continue;
    if (snap.index.phase !== "ready" && snap.index.phase !== "updating") continue;
    if (NO_FILE_NODES.has(name)) continue;
    const overview = await b.getRepoOverview();
    assert.equal(overview.kind, "repo");
    if (overview.kind !== "repo") continue;
    assert.equal(snap.index.done, overview.files, `${name}: status says ${snap.index.done}, Overview says ${overview.files}`);
  }
});

test("a lit set never counts more files or districts than the Overview does", async () => {
  let checked = 0;
  for (const name of Object.keys(scenarios)) {
    const b = settled(name);
    const snap = await b.getSnapshot();
    const h = snap.highlight;
    if (snap.repo == null || h == null) continue;
    const overview = await b.getRepoOverview();
    if (overview.kind !== "repo") continue;
    checked += 1;
    assert.ok(h.lit <= overview.files, `${name}: ${h.lit} lit of ${overview.files} files`);
    assert.ok(h.districts <= overview.units, `${name}: ${h.districts} lit districts of ${overview.units}`);
  }
  assert.ok(checked > 0);
});

test("a blast radius lit in the links scenario stays inside the Overview's totals", async () => {
  const b = settled("links");
  const files = (await b.getSnapshot()).repo == null ? [] : scenarios.links.nodes.filter((n) => n.kind === "file");
  await b.setHighlight("x", files.slice(0, 2).map((n) => n.id), null);
  const snap = await b.getSnapshot();
  const overview = await b.getRepoOverview();
  assert.equal(overview.kind, "repo");
  if (overview.kind !== "repo") return;
  assert.ok(snap.highlight != null && snap.highlight.districts <= overview.units);
});
