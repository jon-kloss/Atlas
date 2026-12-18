import { expect, test } from "./fixtures";

for (const docked of [false, true]) {
  test(`status keeps keyboard focus after dismissal in the ${docked ? "docked inspector" : "native overlay"}`, async ({ page, open }) => {
    if (docked) {
      await page.setViewportSize({ width: 420, height: 752 });
      await page.addInitScript(() => {
        Object.assign(window, {
          __ATLAS_SHELL__: { layout: "docked", region: "inspector", reason: "forced", notice: false, theme: "night" },
        });
      });
    }
    await open("problems");
    const button = page.getByRole("button", { name: "5 parse problems" });
    await button.click();
    await expect(page.getByTestId("problems-list")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(button).toBeFocused();
    await expect(button).toBeInViewport();
    await expect(button).toHaveAttribute("aria-expanded", "false");

    await open("nogit");
    await page.getByRole("button", { name: "Dismiss" }).click();
    const line = page.locator(".status-line");
    await expect(line).toBeFocused();
    await expect(line).toBeInViewport();
  });
}

test("Escape from search returns to the block map, or Native map if there is no canvas", async ({ page }) => {
  for (const scenario of ["small", "emptyrepo"]) {
    await page.goto(`/?mock=${scenario}&blocks`);
    const target = scenario === "small" ? page.getByLabel("Interactive file blocks")
      : page.getByRole("button", { name: "Native map", exact: true });
    await expect(target).toBeVisible();
    await page.keyboard.press("Control+k");
    const field = page.locator(".search-input");
    await expect(field).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(field).toHaveAttribute("aria-expanded", "false");
    await expect(target).toBeFocused();
    await expect(target).toBeInViewport();
  }
});

test("Escape from docked search returns to its rail button when the field unmounts", async ({ page, open }) => {
  await page.addInitScript(() => {
    Object.assign(window, {
      __ATLAS_SHELL__: { layout: "docked", region: "rail", reason: "forced", notice: false, theme: "night" },
    });
  });
  await open("small");
  const button = page.getByRole("button", { name: "Search", exact: true });
  await button.click();
  await expect(page.locator(".search-input")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator(".search-input")).toHaveCount(0);
  await expect(button).toBeFocused();
  await expect(button).toBeInViewport();
});
