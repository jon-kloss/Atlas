// The Connections tab remainder (#566): name baseline, header count, focus, right-to-left names.
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const select = (page: Page, id: string) =>
  page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select(${JSON.stringify(id)}); })()`);

async function docked(page: Page) {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked", region: "inspector", reason: "forced", detail: "x", notice: false,
    };
  });
}

/** Replaces getConnections with one import row for each path, then selects the first file. */
async function withPaths(page: Page, paths: string[]) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    const paths = ${JSON.stringify(paths)};
    api.getConnections = async (id) => ({
      meta: { total: paths.length, grain: "file", includePossible: false, summary: { query: "connections", node: { id }, groups: [] } },
      rows: paths.map((p, k) => ({ id: (k + 4096).toString(16).padStart(16, "0"), kind: "file", direction: "out", edgeKind: "imports",
        confidence: "resolved", depth: 0, level: null, count: 1, group: 0, line: 0, name: p.split("/").pop(), path: p })),
    });
    await api.select("0000000000000001");
  })()`);
}

test("a row with no directory sits on the same baseline as its label and count", async ({ page, open }) => {
  await open("links");
  await withPaths(page, ["README.md", "src/lib.rs"]);
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  const rows = inspector.getByTestId("connections-row");
  await expect(rows).toHaveCount(2);
  const bottoms = await rows.evaluateAll((els) =>
    els.map((el) => {
      const text = (c: Element) => {
        const r = document.createRange();
        r.selectNodeContents(c);
        return r.getBoundingClientRect().bottom;
      };
      return [".connections-base", ".connections-confidence", ".connections-count"].map((s) => text(el.querySelector(s)!));
    }),
  );
  for (const [name, conf, count] of bottoms) {
    expect(Math.abs(name - conf)).toBeLessThan(1);
    expect(Math.abs(name - count)).toBeLessThan(1);
  }
});

// The header counts the distinct files of the rows below it, Possible only when shown (#566).
// Rows are windowed, so the numbers come from the answer, not from what is drawn.
test("the header counts what is listed, and Possible only when shown", async ({ page, open }) => {
  await open("links-many");
  const counts = (await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const f = await window.__atlasApi.getConnections("0000000000000001");
    const out = f.rows.filter((r) => r.direction === "out" && r.edgeKind !== "changesWith");
    const n = (rows) => new Set(rows.map((r) => r.id)).size;
    return { off: n(out.filter((r) => r.confidence !== "possible")), on: n(out) };
  })()`)) as { off: number; on: number };
  expect(counts.on).toBeGreaterThan(counts.off);
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  const header = inspector.getByTestId("connections-direction").first();
  await expect(header).toContainText(`${counts.off} files`);
  await expect(inspector.getByTestId("connections-hidden")).toBeVisible();
  await inspector.getByTestId("connections-possible").check();
  await expect(header).toContainText(`${counts.on} files`);
});

test("Show all moves focus to the Connections tab", async ({ page, open }) => {
  await open("links-many");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByTestId("edges-imports").getByTestId("edges-show-all").click();
  await expect(inspector.getByRole("tab", { name: "Connections" })).toBeFocused();
});

// In sorted order, so the rows are in this order whether or not the tab sorts them.
const ARABIC = [
  "src/مجلد/ملف_طويل_جدا_للاختبار.rs",
  "حزمة/الوحدات/المكونات/المتحكمات/لوحة_الاتصالات.ts",
];

test("docked at 360 px, a right-to-left path shortens each part from its own end", async ({ page, open }) => {
  await page.setViewportSize({ width: 360, height: 752 });
  await docked(page);
  await open("links");
  await withPaths(page, ARABIC);
  const inspector = page.getByLabel("Inspector", { exact: true });
  await inspector.getByRole("tab", { name: "Connections" }).click();
  const rows = inspector.getByTestId("connections-row");
  await expect(rows).toHaveCount(2);
  const m = await rows.evaluateAll((els) =>
    els.map((el) => {
      const d = el.querySelector(".connections-dir") as HTMLElement;
      const b = el.querySelector(".connections-base") as HTMLElement;
      const p = el.querySelector(".connections-path")!.getBoundingClientRect();
      const br = b.getBoundingClientRect();
      return {
        dirDir: getComputedStyle(d).direction, baseDir: getComputedStyle(b).direction,
        isolate: getComputedStyle(d).unicodeBidi, baseIsolate: getComputedStyle(b).unicodeBidi,
        fits: br.left >= p.left - 0.5 && br.right <= p.right + 0.5,
      };
    }),
  );
  for (const r of m) {
    expect(r.isolate).toMatch(/isolate/);
    expect(r.baseIsolate).toMatch(/isolate/);
    expect(r.fits).toBe(true);
  }
  // Rows come sorted by path: "src/..." first. Each part takes the direction of its own first letter.
  expect([m[0].dirDir, m[0].baseDir]).toEqual(["ltr", "rtl"]);
  expect([m[1].dirDir, m[1].baseDir]).toEqual(["rtl", "rtl"]);
});
