// #487: the Open in editor button is themed and clear of the collapse
// button; an empty inspector says why; focus does not jump to the collapse
// button on load (the dev build runs effects twice under React StrictMode).
import { expect, test } from "./fixtures";

const id1 = "0000000000000001";

for (const theme of ["night", "blueprint"] as const) {
  test(`Open in editor is a themed button beside the collapse button (${theme})`, async ({ page, open, shot }) => {
    await open("inspector");
    await page.evaluate(`(async () => {
      await import("/e2eApi.js");
      await window.__atlasApi.setTheme(${JSON.stringify(theme)});
      await window.__atlasApi.select(${JSON.stringify(id1)});
    })()`);
    const inspector = page.locator('[data-region="inspector"]');
    const button = inspector.getByTestId("open-in-editor");
    await expect(button).toBeVisible();
    const toggle = inspector.getByRole("button", { name: "Collapse inspector" });
    const a = (await button.boundingBox())!;
    const b = (await toggle.boundingBox())!;
    expect(a.x + a.width).toBeLessThanOrEqual(b.x);
    // Not the browser's default white button.
    const bg = await button.evaluate((el) => getComputedStyle(el).backgroundColor);
    expect(bg).not.toBe("rgb(239, 239, 239)");
    expect(bg).not.toBe("rgb(255, 255, 255)");
    const border = await button.evaluate((el) => getComputedStyle(el).borderTopWidth);
    expect(border).toBe("1px");
    await shot(`inspector-open-in-editor-${theme}`);
  });
}

test("with no repository the inspector says so in one line", async ({ open, page, shot }) => {
  await open("first");
  await expect(page.locator('[data-region="inspector"]').getByTestId("inspector-empty")).toBeVisible();
  await shot("inspector-empty");
});

test("in the error state the inspector says so", async ({ open, page, shot }) => {
  await open("error");
  await expect(page.locator('[data-region="inspector"]').getByTestId("inspector-empty")).toBeVisible();
  await shot("inspector-error");
});

test("focus does not land on the collapse button on load", async ({ open, page }) => {
  await open("small");
  const label = await page.evaluate(() => document.activeElement?.getAttribute("aria-label") ?? null);
  expect(label).not.toBe("Collapse inspector");
});

for (const [what, node] of [["module", "0000000000000020"], ["district", "0000000000000030"]] as const) {
  test(`a ${what}'s disabled Open in editor shows its reason`, async ({ page, open, shot }) => {
    await open("inspector");
    await page.evaluate(`(async () => {
      await import("/e2eApi.js");
      await window.__atlasApi.select(${JSON.stringify(node)});
    })()`);
    const inspector = page.locator('[data-region="inspector"]');
    await expect(inspector.getByTestId("open-in-editor")).toBeDisabled();
    await expect(inspector.locator(".inspector-action-reason")).toBeVisible();
    await shot(`inspector-reason-${what}`);
  });
}
