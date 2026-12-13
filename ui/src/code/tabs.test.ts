import test from "node:test";
import assert from "node:assert/strict";
import { MAX_TABS, closeTab, mostRecent, openTab, type OpenTab } from "./tabs.ts";

const entry = (n: number) => ({ node: `n${n}`, name: `f${n}.rs`, path: `src/f${n}.rs` });

function fill(count: number): OpenTab[] {
  let tabs: OpenTab[] = [];
  for (let i = 0; i < count; i++) {
    const r = openTab(tabs, entry(i), i + 1);
    assert.ok(r.ok);
    tabs = r.tabs;
  }
  return tabs;
}

test("a new file adds a tab; the same file again only moves it up", () => {
  const a = fill(2);
  assert.deepEqual(a.map((t) => t.node), ["n0", "n1"]);
  const r = openTab(a, entry(0), 99);
  assert.ok(r.ok);
  assert.equal(r.tabs.length, 2);
  assert.equal(r.tabs[0].lastUsed, 99);
  assert.equal(r.closed, null);
  assert.equal(a[0].lastUsed, 1, "the input list is not changed");
});

test("the 21st file closes the least recently used tab", () => {
  let tabs = fill(MAX_TABS);
  // Touch the oldest, so the next oldest is the victim.
  const touched = openTab(tabs, entry(0), 100);
  assert.ok(touched.ok);
  tabs = touched.tabs;
  const r = openTab(tabs, entry(20), 101);
  assert.ok(r.ok);
  assert.equal(r.tabs.length, MAX_TABS);
  assert.equal(r.closed, "n1");
  assert.ok(r.tabs.some((t) => t.node === "n20"));
  assert.ok(!r.tabs.some((t) => t.node === "n1"));
});

test("a tab with unsaved changes is never the victim", () => {
  let tabs = fill(MAX_TABS);
  tabs = tabs.map((t, i) => (i === 0 ? { ...t, dirty: true } : t));
  const r = openTab(tabs, entry(20), 101);
  assert.ok(r.ok);
  assert.equal(r.closed, "n1");
  assert.ok(r.tabs.some((t) => t.node === "n0"));
});

test("when every tab has unsaved changes the file is refused", () => {
  const tabs = fill(MAX_TABS).map((t) => ({ ...t, dirty: true }));
  const r = openTab(tabs, entry(20), 101);
  assert.deepEqual(r, { ok: false, reason: "allUnsaved" });
});

test("closeTab and mostRecent", () => {
  const tabs = fill(5);
  assert.deepEqual(closeTab(tabs, "n2").map((t) => t.node), ["n0", "n1", "n3", "n4"]);
  assert.deepEqual([...mostRecent(tabs, 2)].sort(), ["n3", "n4"]);
});
