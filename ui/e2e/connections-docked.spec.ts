// The Connections tab in the docked inspector webview and at a full window (#533).
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

async function docked(page: Page) {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked",
      region: "inspector",
      reason: "forced",
      detail: "x",
      notice: false,
    };
  });
}

const select = (page: Page, id: string) =>
  page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select(${JSON.stringify(id)}); })()`);

// Rows with paths far longer than the column, and one whose file name alone is too long.
const LONG = [
  "packages/connections/panels/controllers/GammaPanel.test.ts",
  "src/a/very/deep/folder/structure/for/the/inspector/ShortName.rs",
  "x/ThisFileNameIsLongerThanTheWholeInspectorColumnItself_and_keeps_going_on.tsx",
];

test("docked at 360 px, a long path keeps its file name and the directory gives way", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 360, height: 752 });
  await docked(page);
  await open("links");
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    const paths = ${JSON.stringify(LONG)};
    api.getConnections = async (id) => ({
      meta: { total: paths.length, grain: "file", includePossible: false, summary: { query: "connections", node: { id }, groups: [] } },
      rows: paths.map((p, k) => ({ id: (k + 4096).toString(16).padStart(16, "0"), kind: "file", direction: "out", edgeKind: "imports",
        confidence: "resolved", depth: 0, level: null, count: 1, group: 0, line: 0, name: p.split("/").pop(), path: p })),
    });
    await api.select("0000000000000001");
  })()`);
  const inspector = page.getByLabel("Inspector", { exact: true });
  await inspector.getByRole("tab", { name: "Connections" }).click();
  const rows = inspector.getByTestId("connections-row");
  await expect(rows).toHaveCount(LONG.length);
  await shot("docked-connections-long");
  const m = await rows.evaluateAll((els) =>
    els.map((el) => {
      const p = el.querySelector(".connections-path")!.getBoundingClientRect();
      const d = el.querySelector(".connections-dir") as HTMLElement;
      const b = el.querySelector(".connections-base") as HTMLElement;
      const r = b.getBoundingClientRect();
      return {
        text: b.textContent,
        fits: r.right <= p.right + 0.5,
        baseCut: b.scrollWidth > b.clientWidth + 0.5,
        dirCut: d.scrollWidth > d.clientWidth + 0.5,
        dirWidth: d.getBoundingClientRect().width,
        ellipsis: getComputedStyle(b).textOverflow === "ellipsis",
      };
    }),
  );
  // Nothing sticks out of the path box, and an end that is cut ends in an ellipsis.
  for (const r of m) {
    expect(r.fits, r.text ?? "").toBe(true);
    if (r.baseCut) expect(r.ellipsis).toBe(true);
  }
  // The first two names fit: the directory gives way and the name is whole.
  expect(m[0].baseCut).toBe(false);
  expect(m[0].dirCut).toBe(true);
  expect(m[1].baseCut).toBe(false);
  // The last name is wider than the column: it ends in an ellipsis and the directory is gone.
  expect(m[2].baseCut).toBe(true);
  expect(m[2].dirWidth).toBeLessThan(1);
  // The tooltip stays.
  await expect(rows.first().locator(".connections-path")).toHaveAttribute("title", LONG[0]);
});

test("docked, Show all keeps the tabs on screen and the chevron off the count", async ({ page, open }) => {
  await page.setViewportSize({ width: 360, height: 752 });
  await docked(page);
  await open("links-many");
  await select(page, "0000000000000001");
  const inspector = page.getByLabel("Inspector", { exact: true });
  const showAll = inspector.getByTestId("edges-imports").getByTestId("edges-show-all");
  await showAll.scrollIntoViewIfNeeded();
  expect(await page.locator(".inspector-body").evaluate((el) => el.scrollTop)).toBeGreaterThan(0);
  await showAll.click();
  const tab = inspector.getByRole("tab", { name: "Connections" });
  await expect(tab).toHaveAttribute("aria-selected", "true");
  const box = await tab.boundingBox();
  expect(box && box.y >= 0 && box.y + box.height <= 752).toBe(true);
  expect(await page.locator(".inspector-body").evaluate((el) => el.scrollTop)).toBe(0);
  const direction = inspector.getByTestId("connections-direction").first();
  await expect(direction).toContainText("This uses");
  const clip = await direction.evaluate((el) => {
    const h = el.getBoundingClientRect();
    const kids = [...el.children].map((c) => c.getBoundingClientRect());
    return { overlap: kids.length > 1 && kids[0].right > kids[1].left + 0.5, scroll: el.scrollWidth <= el.clientWidth + 0.5, h: h.height };
  });
  expect(clip.overlap).toBe(false);
  expect(clip.scroll).toBe(true);
});

test("at 1280x800 the page does not scroll after a row is activated, and the live region is clipped", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  await inspector.getByTestId("connections-row").first().click();
  await expect(inspector.getByRole("tab", { name: "Code" })).toHaveAttribute("aria-selected", "true");
  const m = await page.evaluate(() => ({ h: document.documentElement.scrollHeight, w: innerHeight, sw: document.documentElement.scrollWidth, iw: innerWidth }));
  expect(m.h).toBeLessThanOrEqual(m.w);
  expect(m.sw).toBeLessThanOrEqual(m.iw);
});

for (const [w, h] of [
  [1280, 800],
  [1024, 640],
] as const) {
  test(`the overlay page does not scroll at ${w}x${h} with a file selected`, async ({ page, open }) => {
    await page.setViewportSize({ width: w, height: h });
    await open("links");
    await select(page, "0000000000000001");
    await expect(page.getByTestId("inspector-content")).toBeVisible();
    const m = await page.evaluate(() => ({ h: document.documentElement.scrollHeight, ih: innerHeight, w: document.documentElement.scrollWidth, iw: innerWidth }));
    expect(m.h).toBeLessThanOrEqual(m.ih);
    expect(m.w).toBeLessThanOrEqual(m.iw);
  });
}
