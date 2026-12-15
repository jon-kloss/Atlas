// The Connections tab (#448) in the browser against the mock backend's
// `links` scenario: groups by direction and kind, the Possible toggle, and a
// row that opens the Code tab.
import { expect, test } from "./fixtures";

test("the Connections tab lists what a file uses and what uses it, and a row opens the code", async ({
  page,
  open,
  shot,
}) => {
  await open("links");
  // The first file of the mock's cycle: it has connections out and in.
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    const cycle = await api.listCycles(false, false);
    await api.select(cycle.rows[0].id);
  })()`);
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  await expect(inspector.getByTestId("connections-direction").first()).toContainText("This uses");
  await expect(inspector.getByTestId("connections-direction")).toContainText(["This uses", "Used by"]);
  await expect(inspector.getByTestId("connections-group").first()).toContainText(/\d+ files?, \d+ references?/);
  await shot("connections-tab");
  await inspector.getByTestId("connections-possible").check();
  await expect(inspector.getByTestId("connections-possible")).toBeChecked();
  await inspector.getByTestId("connections-row").first().click();
  await expect(inspector.getByRole("tab", { name: "Code" })).toHaveAttribute("aria-selected", "true");
});

const select = (page: import("@playwright/test").Page, id: string) =>
  page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select(${JSON.stringify(id)}); })()`);

// #506: the header counts distinct files; changing together has its own heading.
test("a file in two groups counts once, and Changes together has its own heading", async ({ page, open }) => {
  await open("links");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  const directions = inspector.getByTestId("connections-direction");
  await expect(directions).toHaveCount(2);
  await expect(directions.nth(1)).toContainText("Used by");
  await expect(directions.nth(1)).toContainText("1 file");
  await expect(directions.nth(1)).not.toContainText("2 files");
  const together = inspector.getByTestId("connections-together");
  await expect(together).toContainText("Changes together with");
  await expect(together).toContainText("1 file, changed together");
  await expect(together).not.toContainText("reference");
});

// #506: Show all lands on rows, and the tab windows a long list.
test("Show all opens the Connections tab with the rows, windowed", async ({ page, open }) => {
  await open("links-many");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByTestId("edges-imports").getByTestId("edges-show-all").click();
  await expect(inspector.getByRole("tab", { name: "Connections" })).toHaveAttribute("aria-selected", "true");
  await expect(inspector.getByText("Connections are not found yet.")).toHaveCount(0);
  const rows = inspector.getByTestId("connections-row");
  await expect(rows.first()).toBeVisible();
  const drawn = await rows.count();
  expect(drawn).toBeGreaterThan(5);
  expect(drawn).toBeLessThan(40); // windowed: 66 rows exist
});

// #506: a symbol answers.
test("a symbol selection lists connections", async ({ page, open }) => {
  await open("links");
  await select(page, "0000000000000100");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  await expect(inspector.getByText("Could not load the connections.")).toHaveCount(0);
  await expect(inspector.getByTestId("connections-row").first()).toBeVisible();
});

// #506: Esc in the list never drops focus to the page body.
test("Esc in the connections list keeps focus off the body", async ({ page, open }) => {
  await open("links");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  await inspector.getByTestId("connections-row").first().focus();
  await page.keyboard.press("Escape");
  await expect(inspector.getByRole("tab", { name: "Connections" })).toBeFocused();
});

test("Esc in the windowed connections list keeps focus off the body", async ({ page, open }) => {
  await open("links-many");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  const list = inspector.getByTestId("connections-list");
  await list.focus();
  await page.keyboard.press("Escape");
  expect(await page.evaluate(() => document.activeElement === document.body)).toBe(false);
  await inspector.getByTestId("connections-row").first().focus();
  await page.keyboard.press("Escape");
  expect(await page.evaluate(() => document.activeElement === document.body)).toBe(false);
});

// #506: a module and a unit answer in the links scenario.
test("a module and a unit list connections", async ({ page, open }) => {
  await open("links");
  const inspector = page.locator('[data-region="inspector"]');
  for (const id of ["0000000000000020", "0000000000000010"]) {
    await select(page, id);
    await inspector.getByRole("tab", { name: "Connections" }).click();
    await expect(inspector.getByText("Could not load the connections.")).toHaveCount(0);
  }
});
