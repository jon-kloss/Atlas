// The inspector's Code tab (#143) in the browser against the mock backend,
// under the shell's content security policy (the e2e server sends it): the
// editor is drawn and styled, and no policy violation is logged (the
// fixture fails a test on any console error).
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const id = (n: number) => n.toString(16).padStart(16, "0");

async function select(page: Page, node: string) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.select(${JSON.stringify(node)});
  })()`);
}

test("a file opens in the Code tab with line numbers, Plex Mono and colour", async ({ page, open, shot }) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Code" }).click();
  const content = inspector.locator(".cm-content");
  await expect(content).toContainText("src/main.rs");
  await expect(inspector.locator(".cm-lineNumbers")).toBeVisible();
  // Styles from CodeMirror's injected sheet applied under the policy.
  const family = await content.evaluate((el) => getComputedStyle(el.closest(".cm-scroller")!).fontFamily);
  expect(family).toContain("IBM Plex Mono");
  const kw = inspector.locator(".tok-keyword").first();
  await expect(kw).toBeVisible();
  expect(await kw.evaluate((el) => getComputedStyle(el).fontWeight)).toBe("600");
  await expect(inspector.getByRole("button", { name: "main.rs", exact: true })).toBeVisible();
  // Open time of the request to the text, recorded without a threshold (the
  // 150 ms budget is measured on the Mac, SDD 19).
  const ms = await inspector.getByTestId("code-tab").getAttribute("data-open-ms");
  test.info().annotations.push({ type: "open-ms", description: `${ms} (mock backend, 60 lines)` });
  expect(Number(ms)).toBeGreaterThanOrEqual(0);
  await shot("code-night");
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.setTheme("blueprint");
  })()`);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "blueprint");
  await shot("code-blueprint");
});

test("keys typed in the editor go into the file, not to the map; a binary file shows metadata", async ({ page, open }) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Code" }).click();
  const content = inspector.locator(".cm-content");
  await content.click();
  const before = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return JSON.stringify((await window.__atlasApi.getSnapshot()).camera);
  })()`);
  await page.keyboard.press("ArrowUp");
  await page.keyboard.type("wasd");
  const after = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return JSON.stringify((await window.__atlasApi.getSnapshot()).camera);
  })()`);
  expect(after).toBe(before);
  // The file is editable (#144): the keys went into it.
  await expect(content).toContainText("wasd");

  await select(page, id(0x51));
  await expect(inspector.getByTestId("code-binary")).toContainText("logo.png");
  await expect(inspector.locator(".code-editor")).toBeHidden();
});
