// The sample panels of the overlay page: their headings and text, and how the
// text wraps. A pixel comparison alone cannot see a small text change (a
// changed heading is about 30 pixels of a 1280x720 frame, a re-wrapped
// paragraph about 200), so these assert text and line counts directly.
import type { Locator } from "@playwright/test";
import { expect, test } from "./fixtures";

/** Number of lines a block of text is laid out in. */
async function lines(block: Locator): Promise<number> {
  return block.evaluate((el) => {
    const style = getComputedStyle(el);
    const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.2;
    return Math.round(el.getBoundingClientRect().height / lineHeight);
  });
}


// The sample panels are what the shell shows for `--overlay-check` and
// `--bench shell-frame` (#127); a plain browser page asks for them the same way.
const SAMPLE = { samplePanels: true };
async function withSamplePanels(page: import("@playwright/test").Page) {
  await page.addInitScript((shell) => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = shell;
  }, SAMPLE);
}

const PANELS = [
  {
    name: "Translucent panel",
    paragraphs: [
      ["Panel colour at the theme's panel opacity.", 1],
      ["The moving city should show faintly through this panel.", 2],
    ],
  },
  {
    name: "Opaque panel",
    paragraphs: [
      ["Panel colour, fully opaque.", 1],
      ["Nothing of the city should show through this panel.", 2],
    ],
  },
] as const;

for (const panel of PANELS) {
  test(`${panel.name}: heading, text and wrapping`, async ({ page, open, shot }) => {
    await withSamplePanels(page);
    await open();
    const region = page.getByRole("region", { name: panel.name });
    await expect(region.getByRole("heading", { level: 2, name: panel.name, exact: true })).toBeVisible();
    for (const [text, expectedLines] of panel.paragraphs) {
      const p = region.getByText(text, { exact: true });
      await expect(p).toBeVisible();
      expect(await lines(p), `lines of "${text}"`).toBe(expectedLines);
    }
    await shot(panel.name.toLowerCase().replace(/ /g, "-"));
  });
}

test("the text over the scene reads as before", async ({ page, open }) => {
  await withSamplePanels(page);
  await open();
  await expect(page.getByText("Text drawn by the webview directly over the native scene", { exact: true })).toBeVisible();
});
