// The Overview of a module, a district, a region and of nothing selected
// (#139) in the browser against the mock backend. Selection goes through the
// page's API client, as a click on a plate would; the CPU pick of #131 is not
// in a browser. Screenshots go to the gallery only (no reference images).
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const MODULE = "0000000000000020";
const BIG_UNIT = "0000000000000030";
const REGION = "0000000000000008";

async function call(page: Page, body: string) {
  return page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    ${body}
  })()`);
}

const select = (page: Page, node: string) => call(page, `await api.select(${JSON.stringify(node)});`);

test("nothing selected shows the Shape of the repository", async ({ page, open, shot }) => {
  await open("inspector");
  const inspector = page.locator('[data-region="inspector"]');
  const shape = inspector.getByTestId("repo-overview");
  await expect(shape).toBeVisible();
  await expect(shape).toContainText("Shape");
  await expect(shape.getByLabel("File facts")).toContainText("Files");
  await expect(shape.getByTestId("language-row").first()).toContainText("Rust");
  await expect(shape).not.toContainText(/archetype|entry points|bridges|owners|summary/i);
  await shot("overview-repo");
});

test("a module shows its counts and files ranked by lens; the lens switch ranks again", async ({
  page,
  open,
  shot,
}) => {
  await open("inspector");
  await call(page, `await api.setLens("size");`);
  await select(page, MODULE);
  const inspector = page.locator('[data-region="inspector"]');
  await expect(inspector.getByTestId("inspector-name")).toHaveText("src");
  await expect(inspector.getByRole("button", { name: "Go to src/deep" })).toBeVisible();
  const rows = inspector.getByTestId("ranked-row");
  await expect(rows.first()).toContainText("lines");
  await shot("overview-module-size");
  await call(page, `await api.setLens("structure");`);
  // Ranked by reach (#444); the mock has no connections, so 0 each.
  await expect(rows.first()).toContainText("files that depend on it");
  await expect(rows.first()).not.toContainText("lines");
  await shot("overview-module-structure");
});

test("a district shows languages with shares in text and its top 20 files", async ({ page, open, shot }) => {
  await open("inspector");
  await call(page, `await api.setLens("size");`);
  await select(page, BIG_UNIT);
  const inspector = page.locator('[data-region="inspector"]');
  await expect(inspector.getByTestId("language-row").first()).toContainText("100% of lines");
  await expect(inspector.getByTestId("ranked-row")).toHaveCount(20);
  await expect(inspector.getByText("Showing the first 20 of 3,000")).toBeVisible();
  await shot("overview-district");
});

test("a region lists its districts; a ranked row selects and flies to its file", async ({ page, open }) => {
  await open("inspector");
  await select(page, REGION);
  const inspector = page.locator('[data-region="inspector"]');
  await expect(inspector.getByRole("button", { name: "Go to small" })).toBeVisible();
  await select(page, MODULE);
  await inspector.getByTestId("ranked-row").first().click();
  await expect(inspector.getByTestId("inspector-name")).toHaveText(/\.rs$/);
  const level = await call(page, `return (await api.getSnapshot()).location.level;`);
  expect(["files", "symbols", "code"]).toContain(level);
});
