// The identity bar (#130): the breadcrumb follows the location, segments and
// rungs move it, and the bar stays on one line.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

async function call(page: Page, body: string) {
  return page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    ${body}
  })()`);
}

const bar = (page: Page) => page.getByLabel("Identity bar");

for (const width of [1024, 2560]) {
  test(`the bar follows the location on one line at ${width} px`, async ({ page, open, shot }) => {
    await page.setViewportSize({ width, height: 720 });
    await open("small");
    await expect(bar(page).getByRole("button", { name: "Show the whole repository small" })).toBeVisible();
    await expect(bar(page).getByLabel("Branch main")).toBeVisible();

    await call(page, `await api.flyTo({ node: "0000000000000002", level: null });`);
    await expect(bar(page).getByRole("button", { name: "Zoom to file lib.rs" })).toBeVisible();
    await expect(bar(page).getByRole("button", { name: "Jump to Symbols level" })).toHaveAttribute("aria-current", "step");

    // One line, and no wider than 45% of the window.
    const box = await bar(page).boundingBox();
    expect(box?.height).toBeLessThanOrEqual(48);
    expect(box?.width).toBeLessThanOrEqual(width * 0.45 + 1);
    await shot(`identity-${width}`);

    // A segment flies; a rung jumps. The small project skips Systems and Modules.
    // The root unit is named like the repository, so only the badge says it (#489).
    await expect(bar(page).getByRole("button", { name: "Zoom to unit small" })).toHaveCount(0);
    await bar(page).getByRole("button", { name: "Show the whole repository small" }).click();
    await expect(bar(page).getByRole("button", { name: /^Level 2, Modules: not available/ })).toBeDisabled();
    await bar(page).getByRole("button", { name: "Jump to Code level" }).click();
    await expect(bar(page).getByRole("button", { name: "Jump to Code level" })).toHaveAttribute("aria-current", "step");
  });
}

test("Tab reaches the buttons and shows focus", async ({ page, open }) => {
  await open("small");
  await call(page, `await api.flyTo({ node: "0000000000000001", level: null });`);
  await bar(page).getByRole("button", { name: "Show the whole repository small" }).focus();
  await page.keyboard.press("Tab");
  await expect(page.locator(":focus")).toHaveAttribute("aria-label", /^Zoom to module/);
  const outline = await page.locator(":focus").evaluate((el) => getComputedStyle(el).outlineStyle);
  expect(outline).not.toBe("none");
});
