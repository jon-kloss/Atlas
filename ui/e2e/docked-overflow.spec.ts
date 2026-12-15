// The docked pages fit their window (#539): no document scrollbar beside the themed panel ones.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

test.use({ launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

async function as(page: Page, region: "top" | "rail" | "inspector") {
  await page.addInitScript((r) => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked", region: r, reason: "forced", detail: "x", notice: false,
    };
  }, region);
}

const fit = (page: Page) =>
  page.evaluate(() => ({
    doc: document.documentElement.scrollHeight,
    body: document.body.scrollHeight,
    win: window.innerHeight,
  }));

for (const size of [{ width: 360, height: 720 }, { width: 300, height: 500 }]) {
  test(`docked rail page fits its window at ${size.width}x${size.height}`, async ({ page, open }) => {
    await page.setViewportSize(size);
    await as(page, "rail");
    await open("links");
    const rail = page.getByRole("navigation", { name: "Tool rail" });
    await expect(rail).toBeVisible();
    expect((await fit(page)).doc).toBeLessThanOrEqual(size.height);
    await rail.getByRole("button", { name: "Tools" }).click();
    await expect(page.getByLabel("Tool panel")).toBeVisible();
    expect((await fit(page)).doc).toBeLessThanOrEqual(size.height);
  });
}

test("docked top and inspector pages fit their window", async ({ page, open }) => {
  await page.setViewportSize({ width: 360, height: 720 });
  await as(page, "inspector");
  await open("links");
  expect((await fit(page)).doc).toBeLessThanOrEqual(720);
});

test("the docked top page fits its window", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 48 });
  await as(page, "top");
  await open("links");
  expect((await fit(page)).doc).toBeLessThanOrEqual(48);
});

// The overlay page is 32 px too tall in the links scenario; that is #533 item 5
// and its session adds the overlay check.

// #606: the tool picker and the Depth row wrap inside the panel; no sideways scroll.
for (const width of [240, 300, 360]) {
  test(`docked Tools panel does not scroll sideways at ${width} px`, async ({ page, open }) => {
    await page.setViewportSize({ width, height: 752 });
    await as(page, "rail");
    await open("links-many");
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    for (const tool of ["Blast radius", "Path between", "Cycles", "Unused"]) {
      await panel.getByRole("radio", { name: tool }).check({ force: true });
      await panel.getByRole("radio", { name: tool }).focus();
      const m = await panel.evaluate((el) => ({ sw: el.scrollWidth, cw: el.clientWidth }));
      expect(m.sw, tool).toBe(m.cw);
      // The focused choice's whole box (ring included) sits inside the panel.
      const box = await panel.locator("label:has(input:focus)").first().boundingBox();
      const pb = await panel.boundingBox();
      expect(box!.x - 2).toBeGreaterThanOrEqual(pb!.x);
      expect(box!.x + box!.width + 2).toBeLessThanOrEqual(pb!.x + pb!.width);
    }
  });
}

test("Esc on another rail button leaves the Tools panel and the focus alone", async ({ page, open }) => {
  await page.setViewportSize({ width: 360, height: 752 });
  await as(page, "rail");
  await open("links");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Tools" }).click();
  const lenses = rail.getByRole("button", { name: "Lenses" });
  await lenses.focus();
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Tool panel")).toBeVisible();
  await expect(lenses).toBeFocused();
});

// #587: a short docked column with a notice keeps a useful inspector, and the
// legend scrolls inside its box instead of being cut mid-line.
for (const [scenario, size] of [
  ["error", { width: 300, height: 500 }],
  ["error", { width: 300, height: 400 }],
  ["history-short", { width: 300, height: 500 }],
] as const) {
  test(`short docked inspector column, ${scenario} at ${size.width}x${size.height}`, async ({ page, open }) => {
    await page.setViewportSize(size);
    await as(page, "inspector");
    await open(scenario);
    const inspector = page.getByRole("complementary", { name: "Inspector" });
    await expect(inspector).toBeVisible();
    expect((await inspector.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(110);
    expect((await fit(page)).doc).toBeLessThanOrEqual(size.height);
    // The corner scrolls inside itself when its content does not fit.
    const corner = page.getByLabel("Minimap and legend");
    const overflow = await corner.evaluate((el) => getComputedStyle(el).overflowY);
    expect(overflow).toBe("auto");
  });
}
