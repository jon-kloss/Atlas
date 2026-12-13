// The minimap and compass (#134): drawn in the bottom-left corner from the
// city's outline, north up, with the view frame; dragging the frame, a press
// outside it, the arrow keys and the compass move the camera.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const WORLD_W = 900; // the mock city: 900 by 600 cells
const WORLD_H = 600;

async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

const camera = (page: Page) => call<{ centre: [number, number]; heading: number }>(page, "return (await api.getSnapshot()).camera;");

async function canvasBox(page: Page) {
  const box = await page.getByRole("img", { name: /minimap/i }).boundingBox();
  if (!box) throw new Error("no minimap canvas");
  // The fit of a 900 by 600 city with 4 px around: pixels per cell.
  const scale = Math.min((box.width - 8) / WORLD_W, (box.height - 8) / WORLD_H);
  /** Page position of a world point (x east, y north), city centred. */
  const at = (x: number, y: number) => ({ x: box.x + box.width / 2 + x * scale, y: box.y + box.height / 2 - y * scale });
  return { box, scale, at };
}

/** Pixels of the canvas that are not transparent, and how many are close to the accent. */
async function ink(page: Page) {
  return page.evaluate(() => {
    const c = document.querySelector<HTMLCanvasElement>(".minimap-canvas")!;
    const d = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let drawn = 0;
    for (let i = 3; i < d.length; i += 4) if (d[i] > 0) drawn++;
    return { drawn, total: d.length / 4 };
  });
}

test("the minimap sits in the bottom-left corner and draws the city", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  // 30 units, so regions; the project opens at Systems, a wide view frame.
  await open("big");
  await call(page, "await api.fitAll();");
  const corner = page.locator('[data-region="map-corner"]');
  const canvas = page.getByRole("img", { name: /minimap/i });
  await expect(canvas).toBeVisible();
  const [c, m] = [await corner.boundingBox(), await canvas.boundingBox()];
  expect(m!.x).toBeGreaterThanOrEqual(c!.x);
  expect(m!.y + m!.height).toBeLessThanOrEqual(c!.y + c!.height);
  expect(c!.x).toBeLessThan(40);
  // The city and the view frame are drawn: far more than the empty canvas.
  await expect.poll(async () => (await ink(page)).drawn).toBeGreaterThan(2000);
  await shot("night");
  if (process.env.CI) await expect(corner).toHaveScreenshot("corner-night.png");
  await call(page, 'await api.setTheme("blueprint");');
  await expect(page.locator("html")).toHaveAttribute("data-theme", "blueprint");
  await expect.poll(async () => (await ink(page)).drawn).toBeGreaterThan(2000);
  await shot("blueprint");
  if (process.env.CI) await expect(corner).toHaveScreenshot("corner-blueprint.png");
});

test("a project with 30 units shows regions", async ({ page, open }) => {
  await open("big");
  const got = await call<{ count: number; regions: boolean }>(page, "const r = await api.getMinimap(); return r.meta;");
  expect(got.count).toBe(30);
  expect(got.regions).toBe(true);
  await open("small");
  const small = await call<{ count: number; regions: boolean }>(page, "const r = await api.getMinimap(); return r.meta;");
  expect(small.count).toBe(3);
  expect(small.regions).toBe(false);
});

test("dragging the frame moves the camera, and the frame follows", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await call(page, 'await api.fitAll(); await api.jumpToLevel("files");');
  const { at, scale } = await canvasBox(page);
  const from = at(0, 0);
  await page.mouse.move(from.x, from.y);
  await page.mouse.down();
  await page.mouse.move(from.x + 40, from.y - 20, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => (await camera(page)).centre[0]).toBeCloseTo(40 / scale, 0);
  expect((await camera(page)).centre[1]).toBeCloseTo(20 / scale, 0);
});

test("pressing outside the frame recentres there", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await call(page, 'await api.fitAll(); await api.jumpToLevel("files");');
  const { at } = await canvasBox(page);
  const p = at(-300, 150);
  await page.mouse.click(p.x, p.y);
  await expect.poll(async () => (await camera(page)).centre[0]).toBeCloseTo(-300, 0);
  expect((await camera(page)).centre[1]).toBeCloseTo(150, 0);
});

test("the arrow keys move the view and the minimap has a name", async ({ page, open }) => {
  await open("small");
  await call(page, "await api.fitAll();");
  const canvas = page.getByRole("img", { name: /minimap/i });
  await canvas.focus();
  await page.keyboard.press("ArrowRight");
  await expect.poll(async () => (await camera(page)).centre[0]).toBe(45);
  await page.keyboard.press("ArrowUp");
  await expect.poll(async () => (await camera(page)).centre[1]).toBe(45);
});

test("the compass needle follows the heading and one click turns north", async ({ page, open, shot }) => {
  await open("small");
  const needle = page.getByTestId("compass-needle");
  await expect(needle).toHaveAttribute("transform", "rotate(0)");
  await call(page, "await api.setHeading(Math.PI / 2);");
  await expect(needle).toHaveAttribute("transform", "rotate(-90)");
  await shot("compass-east");
  await page.getByRole("button", { name: "Reset rotation" }).click();
  await expect(needle).toHaveAttribute("transform", "rotate(0)");
  expect((await camera(page)).heading).toBe(0);
});
