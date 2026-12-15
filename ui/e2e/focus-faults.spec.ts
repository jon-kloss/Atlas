// Faults found in the docked layout and in focus handling (#520): the error
// card clear of the inspector, one outline on first launch, a focus ring on
// the map and on the resize handle, a pressed Open in editor, and an error
// scenario that agrees with itself.
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const hit = (
  a: { x: number; y: number; width: number; height: number },
  b: { x: number; y: number; width: number; height: number },
) => a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;

async function docked(page: Page, theme: string) {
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
}

for (const theme of ["night", "blueprint"] as const) {
  test(`docked: the index error card covers nothing in the inspector (${theme})`, async ({ page, open, shot }) => {
    await page.setViewportSize({ width: 420, height: 752 });
    await docked(page, theme);
    await open("error");
    const card = page.locator(".status-notice.is-error");
    await expect(card).toContainText("The index failed");
    const inspector = page.getByLabel("Inspector", { exact: true });
    const parts = [
      await inspector.locator(".inspector-toggle").boundingBox(),
      await inspector.getByTestId("inspector-empty").boundingBox(),
    ];
    const c = await card.boundingBox();
    expect(c && parts[0] && parts[1]).toBeTruthy();
    if (c && parts[0] && parts[1]) {
      expect(hit(c, parts[0])).toBe(false);
      expect(hit(c, parts[1])).toBe(false);
      expect(c.y + c.height).toBeLessThanOrEqual(752);
    }
    await shot(`docked-error-${theme}`);
  });
}

test("the error scenario shows no city: an empty minimap beside the error", async ({ page, open }) => {
  await open("error");
  await expect(page.getByTestId("inspector-empty")).toContainText("Indexing stopped");
  const minimap = page.getByTestId("minimap");
  await expect(minimap).toBeVisible();
  const units = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return (await window.__atlasApi.getMinimap()).meta.count;
  })()`);
  expect(units).toBe(0);
});

test("a folder dragged over the drop target leaves it the only outlined thing", async ({ page, open, shot }) => {
  await open("first");
  const row = page.getByRole("button", { name: "Open small" });
  await expect(row).toBeFocused();
  const ring = () => row.evaluate((el) => getComputedStyle(el).outlineStyle);
  expect(await ring()).toBe("solid");
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const store = window.__atlasStore;
    const m = store.getState().mirror;
    store.setState({ mirror: { ...m, drop: { hover: true, notice: null, noticeCount: 0 } } });
  })()`);
  await expect(page.getByTestId("drop-target")).toHaveAttribute("data-hover", "true");
  expect(await ring()).toBe("none");
  await expect(row).toBeFocused();
  await shot("first-launch-drop-one-outline");
});

test("the map shows a focus ring when it has the focus", async ({ page, open, shot }) => {
  await open("small");
  const surface = page.locator(".input-surface");
  await page.keyboard.press("Tab");
  await expect(surface).toBeFocused();
  const style = await surface.evaluate((el) => {
    const s = getComputedStyle(el);
    return { style: s.outlineStyle, width: s.outlineWidth, offset: s.outlineOffset };
  });
  expect(style).toEqual({ style: "solid", width: "2px", offset: "-2px" });
  await shot("map-focus-ring");
});

test("docked: the Resize inspector ring is drawn inside the handle", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 420, height: 752 });
  await docked(page, "night");
  await open("small");
  const handle = page.getByRole("separator", { name: "Resize inspector" });
  await handle.focus();
  await expect(handle).toBeFocused();
  const style = await handle.evaluate((el) => {
    const s = getComputedStyle(el);
    return { style: s.outlineStyle, offset: s.outlineOffset };
  });
  expect(style).toEqual({ style: "solid", offset: "-2px" });
  // Wholly inside the webview, so the inset ring is whole.
  const box = await handle.boundingBox();
  expect(box && box.x).toBeGreaterThanOrEqual(0);
  await shot("docked-resize-focus");
});

test("Open in editor looks different while pressed", async ({ page, open, shot }) => {
  await open("inspector");
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.select("0000000000000001");
  })()`);
  const button = page.locator('[data-region="inspector"]').getByTestId("open-in-editor");
  await expect(button).toBeEnabled();
  const bg = () => button.evaluate((el) => getComputedStyle(el).backgroundColor);
  await button.hover();
  const hover = await bg();
  await page.mouse.down();
  try {
    await expect.poll(bg).not.toBe(hover);
    await shot("open-in-editor-pressed");
  } finally {
    await page.mouse.up();
  }
});
