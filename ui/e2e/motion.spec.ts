import { expect, test } from "./fixtures";

test("live motion changes reach the session and the next frame of the block camera", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/?mock=small&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-zoom", "1");
  await page.evaluate('import("/e2eApi.js").then(() => undefined)');
  const reduced = () => page.evaluate("window.__atlasStore.getState().mirror.reducedMotion");
  await expect.poll(reduced).toBe(false);
  // Register after the key handler schedules its draw. Reading in the same
  // animation frame distinguishes a cut from a fast flight on a slow host.
  const firstFrame = (key: string) => canvas.evaluate((el, key) => {
    el.focus();
    el.dispatchEvent(new KeyboardEvent("keydown", { key, cancelable: true }));
    return new Promise<number>((resolve) => requestAnimationFrame(() => resolve(Number(el.dataset.zoom))));
  }, key);
  const moving = await firstFrame("+");
  expect(moving).toBeGreaterThan(1);
  expect(moving).toBeLessThan(1.4);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(reduced).toBe(true);
  await expect(canvas).toHaveAttribute("data-zoom", "1.4");
  expect(await firstFrame("Home")).toBe(1);
  expect(await firstFrame("+")).toBe(1.4);
  await expect(canvas).toBeFocused();
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect.poll(reduced).toBe(false);
  expect(await firstFrame("Home")).toBeGreaterThan(1);
});

test("reduced motion keeps flow playback and each stop usable", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=search&blocks");
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await button("Flows").click();
  const pane = page.locator(".bw-pane");
  await pane.getByLabel("From", { exact: true }).fill("Cargo.toml");
  await pane.getByLabel("To", { exact: true }).fill(".github/workflows/ci.yml");
  await button("Trace path").click();
  const stops = pane.locator(".bw-row");
  await expect(stops).toHaveCount(3);
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-ribbons", "2");
  const position = () => canvas.evaluate(({ dataset }) => [dataset.x, dataset.z]);
  const start = await position();
  await stops.nth(1).click();
  await expect.poll(position).not.toEqual(start);
  const middle = await position();
  await button("Resume").click();
  await expect(button("Pause")).toBeVisible();
  await expect(stops.last()).toHaveAttribute("aria-pressed", "true", { timeout: 10000 });
  await expect.poll(position).not.toEqual(middle);
  await expect(button("Play flow")).toBeVisible();
  await stops.first().click();
  await expect.poll(position).toEqual(start);
});
