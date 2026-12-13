// Keyboard focus between the map and the panels (#132). The mock backend
// has no map, so the keys go nowhere, but the page keeps the shell's rules:
// the first Tab enters the map, the next moves on to the first panel,
// Shift+Tab comes back, and no key on the map navigates the page's history.
import { expect, test } from "./fixtures";

const active = (page: import("@playwright/test").Page) =>
  page.evaluate(() => {
    const el = document.activeElement;
    return {
      surface: el?.classList.contains("input-surface") ?? false,
      panel: !!el?.closest("[data-panel]"),
      body: el === document.body,
    };
  });

async function setFocus(page: import("@playwright/test").Page, node: unknown) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const store = window.__atlasStore;
    const m = store.getState().mirror;
    store.setState({ mirror: { ...m, focus: ${JSON.stringify(node)} } });
  })()`);
}

test("Tab enters the map, moves on to the panels, and Shift+Tab comes back", async ({
  page,
  open,
  shot,
}) => {
  await open("small");
  await expect(page.getByTestId("api-probe")).toBeVisible();
  const surface = page.locator(".input-surface");
  await expect(surface).toHaveAttribute("role", "application");
  await expect(surface).toHaveAttribute("tabindex", "0");

  await page.evaluate(() =>
    (document.activeElement as HTMLElement | null)?.blur(),
  );
  // The first Tab is the map's: focus lands on the surface, not past it.
  await page.keyboard.press("Tab");
  expect(await active(page)).toEqual({
    surface: true,
    panel: false,
    body: false,
  });
  await shot("keyboard-map-focus");
  // The second moves on to the first panel.
  await page.keyboard.press("Tab");
  expect((await active(page)).panel).toBe(true);
  // Shift+Tab from there comes back to the map.
  await page.keyboard.press("Shift+Tab");
  expect((await active(page)).surface).toBe(true);
  // With a building focused, Tab from the map moves on at once.
  await setFocus(page, {
    id: "0000000000000001",
    kind: "file",
    name: "main.rs",
    path: "src/main.rs",
  });
  await page.keyboard.press("Tab");
  expect((await active(page)).panel).toBe(true);
});

test("keys on the map never navigate the page", async ({ page, open }) => {
  await open("small");
  await expect(page.getByTestId("api-probe")).toBeVisible();
  await page.evaluate(() =>
    history.pushState({}, "", `${location.search}#second`),
  );
  await page.locator(".input-surface").focus();
  for (const key of [
    "Alt+ArrowLeft",
    "Backspace",
    "Alt+ArrowRight",
    "Escape",
    "Enter",
    "2",
  ]) {
    await page.keyboard.press(key);
  }
  // Give a navigation, had one started, the time to land.
  await page.waitForTimeout(200);
  expect(await page.evaluate(() => location.hash)).toBe("#second");
});

// #330: nothing is blurred first. On a fresh page the first Tab is the map's.
test("the first Tab on a fresh page reaches the map, the second the first panel", async ({
  page,
  open,
}) => {
  await open("small");
  await expect(page.getByTestId("api-probe")).toBeVisible();
  await page.keyboard.press("Tab");
  expect(await active(page)).toEqual({
    surface: true,
    panel: false,
    body: false,
  });
  await page.keyboard.press("Tab");
  expect((await active(page)).panel).toBe(true);
});

test("while indexing, the first Tab is the map's and Shift+Tab comes back to it", async ({
  page,
  open,
}) => {
  await open("indexing");
  await expect(page.getByTestId("api-probe")).toBeVisible();
  await page.keyboard.press("Tab");
  expect(await active(page)).toEqual({
    surface: true,
    panel: false,
    body: false,
  });
  await page.keyboard.press("Tab");
  expect((await active(page)).panel).toBe(true);
  await page.keyboard.press("Shift+Tab");
  expect((await active(page)).surface).toBe(true);
  // Shift+Tab off the first element in the tab order leaves the page, as in
  // any browser; that is the document body here, not a trap.
});
