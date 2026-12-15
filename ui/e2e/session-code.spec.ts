// A text hit asks for its code at its line through the session (#528): in the
// docked layout the search rail is its own webview, so the request goes
// through the shared session state (`codeRequest`) and the inspector's webview
// opens the code from it. Each region here is its own page with its own mock,
// so the rail test reads the request back and the overlay test shows the code.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const field = (page: Page) => page.getByRole("combobox", { name: /Search files/ });
const results = (page: Page) => page.getByRole("listbox", { name: "Search results" });

async function snapshot<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

test("docked rail: Enter on a text hit sends show_code and the session carries the request", async ({ page, open }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked",
      region: "rail",
      reason: "forced",
      detail: "--layout docked",
      notice: false,
    };
  });
  await page.setViewportSize({ width: 72, height: 752 });
  await open("small");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Search" }).click();
  await page.setViewportSize({ width: 352, height: 752 });
  await expect(field(page)).toBeFocused();
  await page.keyboard.type("text:main");
  await expect(results(page).getByRole("option").first()).toContainText("line 10");
  await page.keyboard.press("Enter");
  await expect
    .poll(() => snapshot<number | null>(page, "return (await api.getSnapshot()).codeRequest?.line ?? null;"))
    .toBe(10);
  const seq = await snapshot<number>(page, "return (await api.getSnapshot()).codeRequest.seq;");
  expect(seq).toBe(1);
});

test("overlay: Enter on a text hit opens the code panel at the hit's line", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:main");
  await expect(results(page).getByRole("option").first()).toContainText("line 10");
  await page.keyboard.press("Enter");
  const inspector = page.getByLabel("Inspector", { exact: true });
  await expect(inspector.getByRole("tab", { name: "Code", selected: true })).toBeVisible();
  await expect(inspector.locator(".cm-content")).toBeVisible();
});
