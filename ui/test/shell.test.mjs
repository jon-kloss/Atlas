// Unit tests for ui/src/shell.ts with Node's built-in runner (no extra
// dependency). Node strips the TypeScript types when it loads the module.
import test from "node:test";
import assert from "node:assert/strict";
import {
  DEFAULT_CONFIG,
  parseShellConfig,
  reasonText,
  rootClasses,
} from "../src/shell.ts";

test("no shell means the overlay defaults", () => {
  for (const raw of [undefined, null, 42, "docked", []]) {
    assert.deepEqual(parseShellConfig(raw), DEFAULT_CONFIG);
  }
});

test("the docked layout flag reaches the page", () => {
  const c = parseShellConfig({
    layout: "docked",
    region: "rail",
    reason: "self-test-failed",
    detail: "the webview is opaque",
    notice: true,
  });
  assert.equal(c.layout, "docked");
  assert.equal(c.region, "rail");
  assert.equal(c.notice, true);
  assert.deepEqual(rootClasses(c), ["layout-docked", "region-rail"]);
  assert.equal(reasonText(c), "The compositing self-test failed. The webview is opaque.");
});

test("regions follow the layout", () => {
  assert.equal(parseShellConfig({ layout: "overlay", region: "rail" }).region, "full");
  assert.equal(parseShellConfig({ layout: "docked", region: "full" }).region, "inspector");
  assert.equal(parseShellConfig({ layout: "docked" }).region, "inspector");
  // The docked top bar (#128); never in overlay.
  assert.equal(parseShellConfig({ layout: "docked", region: "top" }).region, "top");
  assert.deepEqual(rootClasses(parseShellConfig({ layout: "docked", region: "top" })), [
    "layout-docked",
    "region-top",
  ]);
  assert.equal(parseShellConfig({ layout: "overlay", region: "top" }).region, "full");
  assert.equal(parseShellConfig({ layout: "docked", region: "bottom" }).region, "inspector");
});

test("self-test only in overlay, notice only in docked", () => {
  const t = parseShellConfig({ layout: "overlay", selfTest: true, notice: true });
  assert.equal(t.selfTest, true);
  assert.equal(t.notice, false);
  assert.deepEqual(rootClasses(t), ["layout-overlay", "region-full", "selftest"]);
  const d = parseShellConfig({ layout: "docked", selfTest: true, notice: true });
  assert.equal(d.selfTest, false);
  assert.equal(d.notice, true);
});

test("bad values fall back instead of breaking the page", () => {
  const c = parseShellConfig({
    layout: "sideways",
    region: 7,
    selfTest: "yes",
    opaquePage: 1,
    reason: "<script>",
    detail: { x: 1 },
  });
  assert.deepEqual(c, DEFAULT_CONFIG);
});

test("opaque page flag adds its class", () => {
  const c = parseShellConfig({ layout: "overlay", selfTest: true, opaquePage: true });
  assert.ok(rootClasses(c).includes("opaque-page"));
});

test("bench busy flag animates the overlay page only", () => {
  const busy = parseShellConfig({ layout: "overlay", benchBusy: true });
  assert.equal(busy.benchBusy, true);
  assert.ok(rootClasses(busy).includes("bench-busy"));
  assert.equal(parseShellConfig({ layout: "overlay" }).benchBusy, false);
  assert.equal(parseShellConfig({ layout: "overlay", benchBusy: "yes" }).benchBusy, false);
  assert.equal(parseShellConfig({ layout: "docked", benchBusy: true }).benchBusy, false);
  assert.equal(
    parseShellConfig({ layout: "overlay", selfTest: true, benchBusy: true }).benchBusy,
    false,
  );
});

test("the start-up theme reaches the page, night by default", () => {
  assert.equal(DEFAULT_CONFIG.theme, "night");
  assert.equal(parseShellConfig({ layout: "overlay", theme: "blueprint" }).theme, "blueprint");
  assert.equal(parseShellConfig({ layout: "docked", theme: "blueprint" }).theme, "blueprint");
  for (const theme of ["dark", "", 1, null]) {
    assert.equal(parseShellConfig({ layout: "overlay", theme }).theme, "night");
  }
});
