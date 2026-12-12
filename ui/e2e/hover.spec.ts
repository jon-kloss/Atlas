// The hover readout (#131): Rust picks what is under the pointer and sends
// `hoverChanged`; the page shows it in a card beside the pointer over the
// map. The mock backend has no picking, so the test sets the hover target
// in the page's store as the event would.
import { expect, test } from "./fixtures";

async function hover(page: import("@playwright/test").Page, node: unknown) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const store = window.__atlasStore;
    const m = store.getState().mirror;
    store.setState({ mirror: { ...m, hover: ${JSON.stringify(node)} } });
  })()`);
}

test("the hover card follows the pointer over the map and hides over panels", async ({
  page,
  open,
  shot,
}) => {
  await open("small");
  await expect(page.getByTestId("api-probe")).toBeVisible();
  const card = page.getByTestId("hover-card");
  await hover(page, {
    id: "0000000000000001",
    kind: "file",
    name: "main.rs",
    path: "src/main.rs",
  });
  // Over the map, between the panels.
  await page.mouse.move(600, 300);
  await expect(card).toBeVisible();
  await expect(card).toContainText("main.rs");
  await expect(card).toContainText("File");
  await expect(card).toContainText("src/main.rs");
  const box = await card.boundingBox();
  expect(box).not.toBeNull();
  // Beside the pointer, never under it.
  expect(box!.x).toBeGreaterThan(600);
  expect(box!.y).toBeGreaterThan(300);
  await shot("hover-card");

  // It follows the pointer.
  await page.mouse.move(500, 400);
  await expect.poll(async () => (await card.boundingBox())?.x).toBeLessThan(600);

  // The card takes no pointer events: what is under it is the map.
  const under = await page.evaluate(() => {
    const el = document.querySelector('[data-testid="hover-card"]') as HTMLElement;
    const r = el.getBoundingClientRect();
    return document.elementFromPoint(r.x + 4, r.y + 4)?.className;
  });
  expect(under).toBe("input-surface");

  // Hidden while a button is held, back after release.
  await page.mouse.down();
  await page.mouse.move(505, 400);
  await expect(card).toBeHidden();
  await page.mouse.up();
  await page.mouse.move(500, 400);
  await expect(card).toBeVisible();

  // Hidden over a panel.
  const identity = page.locator('[data-region="identity"]');
  const ib = await identity.boundingBox();
  await page.mouse.move(ib!.x + 10, ib!.y + 10);
  await expect(card).toBeHidden();

  // Nothing hovered: hidden.
  await page.mouse.move(600, 300);
  await expect(card).toBeVisible();
  await hover(page, null);
  await expect(card).toBeHidden();
});
