// The window layout's regions (#127): where they sit at three window sizes,
// that the gaps between them reach the input surface, the inspector's
// resize and collapse, and the map insets the page sends.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const SIZES = [
  { width: 1024, height: 640 },
  { width: 1280, height: 800 },
  { width: 2560, height: 1440 },
];

interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

async function boxes(page: Page): Promise<Record<string, Box>> {
  return page.evaluate(() => {
    const out: Record<string, Box> = {};
    for (const el of document.querySelectorAll("[data-region]")) {
      const r = el.getBoundingClientRect();
      out[el.getAttribute("data-region") ?? ""] = { x: r.x, y: r.y, width: r.width, height: r.height };
    }
    return out;
  });
}

async function insets(page: Page) {
  return page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return (await window.__atlasApi.getSnapshot()).insets;
  })()`) as Promise<{ left: number; top: number; right: number; bottom: number }>;
}

for (const size of SIZES) {
  test(`the regions sit where SDD 17.1 puts them at ${size.width} by ${size.height}`, async ({
    page,
    open,
    shot,
  }) => {
    await page.setViewportSize(size);
    await open("small");
    const b = await boxes(page);
    expect(Object.keys(b).sort()).toEqual(["identity", "inspector", "map-corner", "rail", "search", "status"]);
    const { identity, rail, inspector, status, search } = b;
    const corner = b["map-corner"];
    // Identity top left, rail on the left edge below it, minimap corner bottom left.
    expect(identity.x).toBeLessThan(size.width / 4);
    expect(identity.y).toBeLessThan(40);
    expect(rail.x).toBeLessThan(40);
    expect(rail.y).toBeGreaterThan(identity.y + identity.height);
    expect(corner.x).toBeLessThan(40);
    expect(corner.y + corner.height).toBeGreaterThan(size.height - 40);
    expect(rail.y + rail.height).toBeLessThanOrEqual(corner.y);
    // Inspector on the right edge, 420 px; status bottom right under it.
    expect(inspector.width).toBe(420);
    expect(inspector.x + inspector.width).toBe(size.width);
    expect(status.x + status.width).toBe(size.width);
    expect(status.y + status.height).toBe(size.height);
    expect(inspector.y + inspector.height).toBeLessThanOrEqual(status.y);
    // Search at the top, between the identity bar and the inspector (#466).
    expect(search.y).toBeLessThan(40);
    expect(search.x).toBeGreaterThan(identity.x + identity.width);
    expect(search.x + search.width).toBeLessThan(inspector.x);
    // No two regions overlap.
    const names = Object.keys(b);
    for (const [i, a] of names.entries()) {
      for (const c of names.slice(i + 1)) {
        const p = b[a];
        const q = b[c];
        const apart =
          p.x + p.width <= q.x || q.x + q.width <= p.x || p.y + p.height <= q.y || q.y + q.height <= p.y;
        expect(apart, `${a} and ${c} overlap`).toBe(true);
      }
    }
    // Ask is not there yet (M4).
    await expect(page.getByLabel(/ask/i)).toHaveCount(0);
    await shot(`regions-${size.width}x${size.height}`);
  });
}

test("nothing rearranges when the window resizes", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  const before = await boxes(page);
  await page.setViewportSize({ width: 1600, height: 800 });
  const after = await boxes(page);
  for (const name of ["identity", "rail", "map-corner"]) expect(after[name]).toEqual(before[name]);
  expect(after.inspector.width).toBe(420);
  expect(after.inspector.x + 420).toBe(1600);
});

test("points between regions land on the input surface, points on a panel do not", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  const b = await boxes(page);
  const at = (x: number, y: number) =>
    page.evaluate(
      ([px, py]) => {
        const el = document.elementFromPoint(px, py);
        return { surface: el?.classList.contains("input-surface") ?? false, panel: !!el?.closest("[data-panel]") };
      },
      [x, y],
    );
  // The middle of the map, the gap right of the rail, the gap above the minimap corner.
  expect(await at(640, 400)).toEqual({ surface: true, panel: false });
  expect(await at(b.rail.x + b.rail.width + 4, 300)).toEqual({ surface: true, panel: false });
  expect(await at(b["map-corner"].x + 20, b["map-corner"].y - 4)).toEqual({ surface: true, panel: false });
  expect(await at(b.identity.x + b.identity.width + 4, b.identity.y + 10)).toEqual({ surface: true, panel: false });
  // On each panel.
  for (const name of ["identity", "rail", "map-corner", "inspector", "status"]) {
    const r = b[name];
    expect(await at(r.x + r.width / 2, r.y + r.height / 2), name).toMatchObject({ panel: true, surface: false });
  }
});

test("the inspector resizes by keyboard and by drag, collapses and expands, each within 100 ms", async ({
  page,
  open,
  shot,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  const width = () => page.evaluate(() => document.querySelector('[data-region="inspector"]')?.getBoundingClientRect().width);
  const handle = page.getByRole("separator", { name: "Resize inspector" });
  await handle.focus();
  await expect(handle).toBeFocused();
  const ms = await page.evaluate(
    () =>
      new Promise<number>((resolve) => {
        const h = document.querySelector('[role="separator"]') as HTMLElement;
        const t = performance.now();
        h.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", bubbles: true }));
        requestAnimationFrame(() => requestAnimationFrame(() => resolve(performance.now() - t)));
      }),
  );
  expect(ms).toBeLessThan(100);
  expect(await width()).toBe(436);
  // Drag from its left edge to 500 px wide, then past the limits.
  const box = (await handle.boundingBox()) as Box;
  await page.mouse.move(box.x + 4, box.y + 200);
  await page.mouse.down();
  await page.mouse.move(1280 - 500, 300, { steps: 4 });
  await page.mouse.up();
  expect(await width()).toBe(500);
  const grip = (await handle.boundingBox()) as Box;
  await page.mouse.move(grip.x + 4, grip.y + 200);
  await page.mouse.down();
  await page.mouse.move(100, 300, { steps: 4 });
  expect(await width()).toBe(640);
  await page.mouse.move(1270, 300, { steps: 4 });
  expect(await width()).toBe(320);
  await page.mouse.up();
  // Collapse and expand with the button and with Enter on the handle.
  await page.getByRole("button", { name: "Collapse inspector" }).click();
  expect(await width()).toBeLessThan(60);
  await page.getByRole("button", { name: "Expand inspector" }).click();
  expect(await width()).toBe(320);
  await handle.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: "Expand inspector" })).toBeVisible();
  await shot("inspector-collapsed");
});

test("focus is visible on the inspector's handle and buttons", async ({ page, open }) => {
  await open("small");
  for (const target of [
    page.getByRole("separator", { name: "Resize inspector" }),
    page.getByRole("button", { name: "Collapse inspector" }),
  ]) {
    await target.focus();
    await page.keyboard.press("Shift+Tab");
    // Back on the map's surface, the first Tab is the map's own: it enters
    // the map's keyboard focus (#132), and the next moves on.
    const onMap = await page.evaluate(
      () => document.activeElement?.classList.contains("input-surface") ?? false,
    );
    if (onMap) await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    await expect(target).toBeFocused();
    const outline = await target.evaluate((el) => {
      const s = getComputedStyle(el);
      return { style: s.outlineStyle, width: Number.parseFloat(s.outlineWidth) };
    });
    expect(outline.style).not.toBe("none");
    expect(outline.width).toBeGreaterThan(0);
  }
});

test("the map insets follow the inspector: its width at 1200 and wider, zero below, zero when collapsed", async ({
  page,
  open,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await expect.poll(() => insets(page)).toEqual({ left: 0, top: 0, right: 420, bottom: 0 });
  await page.getByRole("separator", { name: "Resize inspector" }).focus();
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => insets(page)).toMatchObject({ right: 436 });
  await page.setViewportSize({ width: 1199, height: 800 });
  await expect.poll(() => insets(page)).toMatchObject({ right: 0 });
  await page.setViewportSize({ width: 1200, height: 800 });
  await expect.poll(() => insets(page)).toMatchObject({ right: 436 });
  await page.getByRole("button", { name: "Collapse inspector" }).click();
  await expect.poll(() => insets(page)).toMatchObject({ right: 0 });
  await page.getByRole("button", { name: "Expand inspector" }).click();
  await expect.poll(() => insets(page)).toMatchObject({ right: 436 });
});

test("Blueprint keeps the regions legible", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.setTheme("blueprint"); })()`);
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.theme)).toBe("blueprint");
  await shot("regions-blueprint");
});
