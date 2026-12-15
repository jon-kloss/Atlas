// The docked arrangement (#128): each of the three webviews Rust places
// around the map, at its real size, from the same components as the overlay.
// The shell is not here: each region is its own page, as each webview is.
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

async function as(page: Page, region: "top" | "rail" | "inspector", notice = false) {
  await page.addInitScript(
    ([r, n]) => {
      (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
        layout: "docked",
        region: r,
        reason: n ? "self-test-failed" : "forced",
        detail: n ? "the webview was opaque" : "--layout docked",
        notice: n,
      };
    },
    [region, notice] as const,
  );
}

test("the top bar shows the identity bar and the hover readout", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 48 });
  await as(page, "top");
  await open("small");
  await expect(page.getByLabel("Identity bar")).toBeVisible();
  await expect(page.getByTestId("hover-line")).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Tool rail" })).toHaveCount(0);
  await shot("docked-top");
});

test("the rail column opens a tool panel beside the rail", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 72, height: 752 });
  await as(page, "rail");
  await open("small");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await expect(rail).toBeVisible();
  await shot("docked-rail");
  await rail.getByRole("button", { name: "Lenses" }).click();
  // Rust widens the webview; the page asks for it and the snapshot follows.
  await page.setViewportSize({ width: 352, height: 752 });
  const panel = page.getByLabel("Tool panel");
  await expect(panel.getByRole("radiogroup", { name: "Lens" })).toBeVisible();
  const railBox = await rail.boundingBox();
  const panelBox = await panel.boundingBox();
  expect(railBox && panelBox && panelBox.x >= railBox.x + railBox.width - 1).toBe(true);
  await shot("docked-rail-open");
});

test("the inspector column stacks inspector, minimap and legend, and status", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 420, height: 752 });
  await as(page, "inspector", true);
  await open("small");
  await expect(page.getByText("Transparent layer not available.")).toBeVisible();
  const inspector = await page.getByLabel("Inspector", { exact: true }).boundingBox();
  const corner = await page.getByLabel("Minimap and legend").boundingBox();
  const status = await page.getByLabel("Status", { exact: true }).boundingBox();
  expect(inspector && corner && status).toBeTruthy();
  if (inspector && corner && status) {
    // One column, top to bottom, the full width, nothing overlapping.
    expect(inspector.y + inspector.height).toBeLessThanOrEqual(corner.y + 1);
    expect(corner.y + corner.height).toBeLessThanOrEqual(status.y + 1);
    expect(Math.round(status.y + status.height)).toBe(752);
    for (const b of [inspector, corner, status]) expect(Math.round(b.width)).toBeGreaterThanOrEqual(400);
  }
  await shot("docked-inspector");
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(page.getByText("Transparent layer not available.")).toHaveCount(0);
});

for (const theme of ["night", "blueprint"] as const) {
  test(`the short-history notice in the inspector column covers neither the inspector header nor its button (${theme})`, async ({
    page,
    open,
  }) => {
    await page.setViewportSize({ width: 420, height: 752 });
    await page.addInitScript((th) => {
      (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
        layout: "docked",
        region: "inspector",
        reason: "forced",
        detail: "x",
        notice: false,
        theme: th,
      };
    }, theme);
    await open("history-short");
    const notice = page.locator('[data-notice="short-history"]');
    await expect(notice).toBeVisible();
    await expect(notice).toContainText("History is short");
    const inspector = page.getByLabel("Inspector", { exact: true });
    const header = await inspector.getByRole("heading").first().boundingBox();
    const collapse = await inspector.locator(".inspector-toggle").boundingBox();
    const n = await notice.boundingBox();
    expect(n && header && collapse).toBeTruthy();
    const hit = (a: { x: number; y: number; width: number; height: number }, b: typeof a) =>
      a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
    if (n && header && collapse) {
      expect(hit(n, header)).toBe(false);
      expect(hit(n, collapse)).toBe(false);
      expect(n.y + n.height).toBeLessThanOrEqual(752);
    }
    if (process.env.CI) await expect(page).toHaveScreenshot(`docked-short-history-${theme}.png`);
  });
}
