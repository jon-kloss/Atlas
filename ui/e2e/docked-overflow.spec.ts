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
