// A code request marks its line and leaves the inspector header in place (#601).
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const id = (n: number) => n.toString(16).padStart(16, "0");
const BIG = id(0x50);

async function api(page: Page, body: string) {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`);
}

async function checks(page: Page, line: number) {
  const inspector = page.getByLabel("Inspector", { exact: true });
  const marked = inspector.locator(".cm-jump-line");
  await expect(marked).toHaveCount(1);
  await expect(marked).toContainText(`function_${line - 2}()`);
  await expect(inspector.locator(".cm-jump-gutter")).toHaveText(String(line));
  await expect(inspector.getByTestId("code-note")).toHaveText(`Line ${line}.`);
  // The mark is a background from a theme token, and the header did not move.
  const bg = await marked.evaluate((el) => getComputedStyle(el).backgroundColor);
  expect(bg).not.toBe("rgba(0, 0, 0, 0)");
  const body = page.locator(".inspector-body").first();
  expect(await body.evaluate((el) => el.scrollTop)).toBe(0);
  await expect(inspector.getByRole("heading").first()).toBeInViewport();
  return inspector;
}

for (const docked of [false, true]) {
  for (const theme of ["night", "blueprint"] as const) {
    test(`a jump marks the line and keeps the inspector header (${docked ? "docked" : "overlay"}, ${theme})`, async ({ page, open, shot }) => {
      await page.addInitScript(
        ([d, th]) => {
          (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
            layout: d ? "docked" : "overlay", region: d ? "inspector" : "overlay", reason: "forced", detail: "x", notice: false, theme: th,
          };
        },
        [docked, theme] as const,
      );
      await page.setViewportSize(docked ? { width: 420, height: 800 } : { width: 1280, height: 800 });
      await open("inspector");
      await api(page, `await api.select(${JSON.stringify(BIG)}); await api.showCode(${JSON.stringify(BIG)}, 1000);`);
      const inspector = await checks(page, 1000);
      await shot(`code-jump-${docked ? "docked" : "overlay"}-${theme}`);
      // Moving the cursor ends the mark and its note.
      await inspector.locator(".cm-content").evaluate((el) => (el as HTMLElement).focus({ preventScroll: true }));
      await page.keyboard.press("ArrowDown");
      await expect(inspector.locator(".cm-jump-line")).toHaveCount(0);
      await expect(inspector.getByTestId("code-note")).toHaveText("");
      // Another request marks another line.
      await api(page, `await api.showCode(${JSON.stringify(BIG)}, 1);`);
      await expect(inspector.locator(".cm-jump-gutter")).toHaveText("1");
      await api(page, `await api.showCode(${JSON.stringify(BIG)}, 2000);`);
      await expect(inspector.locator(".cm-jump-gutter")).toHaveText("2000");
      expect(await page.locator(".inspector-body").first().evaluate((el) => el.scrollTop)).toBe(0);
    });
  }
}

test("a text hit at the first, a middle and the last line of a mock file opens without a console error", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("inspector");
  const seen = new Set<number>();
  // "config" is on the first, middle and last lines of src/main.rs and src/lib.rs
  // in the mock (#521): lines past a short file's end are kept on its last line.
  for (let i = 0; i < 8; i++) {
    await page.keyboard.press("Control+K");
    await page.keyboard.type("text:config");
    const options = page.getByRole("listbox", { name: "Search results" }).getByRole("option");
    await expect(options.nth(i)).toContainText("line");
    const label = (await options.nth(i).textContent()) ?? "";
    seen.add(Number(/line (\d+)/.exec(label)?.[1]));
    for (let k = 0; k < i; k++) await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(page.getByLabel("Inspector", { exact: true }).locator(".cm-jump-line")).toHaveCount(1);
  }
  expect(seen.size).toBeGreaterThanOrEqual(3);
  expect(seen.has(1)).toBe(true);
});
