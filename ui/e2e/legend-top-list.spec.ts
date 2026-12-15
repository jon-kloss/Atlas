// The legend and the top list (#560, story 17): with nothing selected the
// inspector's Overview ends in the 20 highest-ranked files for the lens, each
// row flying to its building, and the legend names the lens and its scale. The
// time-window control has no lens that uses it yet (story 15), so it is
// covered by DOM tests only. Screenshots go to the gallery (no references).
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const legend = (page: Page) => page.getByRole("group", { name: "Legend" });
const setLens = (page: Page, lens: string) =>
  page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.setLens(${JSON.stringify(lens)}); })()`);

test("nothing selected: the top list follows the lens and a row flies to its file", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("inspector");
  await setLens(page, "size");
  const shape = page.locator('[data-region="inspector"]').getByTestId("repo-overview");
  const list = shape.locator(".overview-ranked");
  await expect(list.getByRole("heading")).toHaveText("Top files by Size");
  const rows = list.getByTestId("ranked-row");
  await expect(rows.first()).toContainText("lines");
  expect(await rows.count()).toBeLessThanOrEqual(20);
  await expect(legend(page).getByTestId("legend-range")).toBeVisible();
  await shot("legend-top-list-size-night");

  await setLens(page, "structure");
  await expect(list.getByRole("heading")).toHaveText("Top files by Structure");
  await rows.first().click();
  await expect(page.getByTestId("inspector-name")).toHaveText(/\.\w+$/);
});

test("the legend and top list in Blueprint at 1024 by 640", async ({ page, open, shot }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { theme: "blueprint" };
  });
  await page.setViewportSize({ width: 1024, height: 640 });
  await open("inspector");
  await setLens(page, "unused");
  await expect(legend(page).getByRole("list", { name: "Classes" })).toBeVisible();
  await expect(page.getByRole("heading", { name: "Top files by Unused" })).toBeVisible();
  await shot("legend-top-list-unused-blueprint");
});

test("docked: the legend sits with the inspector and the list is there", async ({ page, open, shot }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked",
      region: "inspector",
      reason: "forced",
      detail: "--layout docked",
      notice: false,
    };
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("inspector");
  await expect(legend(page)).toBeVisible();
  await expect(page.getByTestId("repo-overview").getByRole("heading", { name: /^Top files by/ })).toBeVisible();
  await shot("legend-top-list-docked");
});
