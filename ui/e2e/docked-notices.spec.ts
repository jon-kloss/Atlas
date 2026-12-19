// #617: the one-time shell notice and the status notices can coexist.
import type { Locator, Page } from "@playwright/test";
import { expect, test } from "./fixtures";

test.use({ launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

async function tabTo(page: Page, target: Locator) {
  // Let the browser scroll the focused control into view. Clicking it or
  // calling scrollIntoView would hide a broken keyboard path.
  for (let i = 0; i < 25; i++) {
    await page.keyboard.press("Tab");
    if (await target.evaluate((el) => el === document.activeElement)) break;
  }
  await expect(target).toBeFocused();
  await expect(target).toBeInViewport({ ratio: 1 });
}

for (const height of [400, 500]) {
  for (const theme of ["night", "blueprint"]) {
    for (const scenario of ["error", "history-short"]) {
      test(`docked shell and ${scenario} notices at 300x${height} (${theme})`, async ({ page, open, shot }) => {
        await page.setViewportSize({ width: 300, height });
        await page.addInitScript((theme) => {
          Object.assign(window, {
            __ATLAS_SHELL__: { layout: "docked", region: "inspector", reason: "forced", detail: "x", notice: true, theme },
          });
        }, theme);
        await open(scenario);

        const error = scenario === "error";
        const shell = page.locator(".notice");
        const card = page.locator(error ? '[data-notice="index-error"]' : '[data-notice="short-history"]');
        const line = error ? page.getByRole("button", { name: "Index error" }) : page.getByTestId("status-text");
        await expect(shell.getByText("Transparent layer not available.")).toBeInViewport();
        await expect(card.getByText(error ? "The index failed" : /History is short/)).toBeInViewport();
        await expect(line).toBeInViewport({ ratio: 1 });

        // An overflow-hidden column can clip the footer even when the page fits.
        const fits = () => page.getByRole("main").evaluate((column) =>
          [document.documentElement, document.body, column].every(
            (el) => el.scrollHeight <= window.innerHeight && el.scrollTop === 0,
          ),
        );
        expect(await fits()).toBe(true);
        await shot("docked-notices");

        await tabTo(page, shell.getByRole("button", { name: "Dismiss" }));
        await tabTo(page, card.getByRole("button", { name: error ? "Rebuild index" : "Dismiss" }));
        await expect(line).toBeInViewport({ ratio: 1 });
        expect(await fits()).toBe(true);
        await shot("docked-notices-focused");
      });
    }
  }
}
