// The highlight set (#348, usability ideas 5.3 and 5.4): with a search result
// lit, the legend's first line says what is lit and what is dimmed, the
// minimap marks the lit buildings, and Clear puts the plain lens back.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const legend = (page: Page) => page.getByRole("group", { name: "Legend" });

// e2eApi.js is built by e2e/vite.e2e.config.ts and shares the app's client.
async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

/** Minimap pixels close to the accent colour: the marks, and the view frame's edge. */
async function accentInk(page: Page): Promise<number> {
  return page.evaluate(() => {
    const c = document.querySelector<HTMLCanvasElement>(".minimap-canvas")!;
    const probe = document.createElement("span");
    probe.style.color = "var(--accent)";
    document.body.appendChild(probe);
    const [r, g, b] = getComputedStyle(probe).color.match(/\d+/g)!.map(Number);
    probe.remove();
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let n = 0;
    for (let i = 0; i < d.length; i += 4) {
      if (d[i + 3] > 200 && Math.abs(d[i] - r) + Math.abs(d[i + 1] - g) + Math.abs(d[i + 2] - b) < 30) n++;
    }
    return n;
  });
}

test("a lit set: the legend's first line, minimap marks, and Clear", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("highlight");
  const line = legend(page).getByTestId("legend-highlight");
  await expect(line).toContainText("Search: database (topic).");
  await expect(line).toContainText("Lit: 12 files in 3 districts, 1 not on the map. Dimmed: everything else.");
  await expect(line.locator('[aria-live="polite"]')).toHaveCount(1);
  const clear = legend(page).getByRole("button", { name: "Clear highlight" });
  await expect(clear).toBeVisible();

  const minimap = page.getByRole("img", { name: /minimap/i });
  await expect(minimap).toBeVisible();
  // The twelve marks add accent pixels over what the view frame alone draws.
  await expect.poll(() => accentInk(page)).toBeGreaterThan(0);
  const lit = await accentInk(page);
  await shot("highlight-night");

  // Clear from the keyboard: the line goes, the marks go, the lens stays.
  await clear.focus();
  await page.keyboard.press("Enter");
  await expect(legend(page).getByRole("button", { name: "Clear highlight" })).toHaveCount(0);
  await expect(line).toHaveText("");
  await expect(legend(page).getByText("Lens", { exact: false }).first()).toBeVisible();
  await expect.poll(() => accentInk(page)).toBeLessThan(lit);
  expect(await call(page, "return (await api.getSnapshot()).highlight;")).toBeNull();
  await shot("cleared-night");
});

test("lighting a set from the API shows the line, and a new set replaces it", async ({ page, open }) => {
  await open("small");
  const line = legend(page).getByTestId("legend-highlight");
  await expect(line).toHaveText("");
  await call(page, 'await api.setHighlight("Search: main", ["0000000000000001"]);');
  await expect(line).toContainText("Search: main. Lit: 1 file in 1 district. Dimmed: everything else.");
  await call(page, 'await api.setHighlight("Search: <b>lib</b>", ["0000000000000001", "0000000000000002"]);');
  await expect(line).toContainText("Search: <b>lib</b>. Lit: 2 files in 2 districts.");
  await expect(line.locator("b")).toHaveCount(0);
});
