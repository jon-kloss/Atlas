// First launch (#137, SDD 17.3, 21): the drop target with the recent
// repositories, in the browser against the mock backend. A native drop
// cannot be made here, so the tests set the drop state in the page's store as
// Rust's `dropChanged` event would; the drop rules are tested in Rust.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

async function setDrop(page: Page, drop: unknown) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const store = window.__atlasStore;
    const m = store.getState().mirror;
    store.setState({ mirror: { ...m, drop: ${JSON.stringify(drop)} } });
  })()`);
}

test("no repository: the sentence, the target and the recent list, and no map content", async ({
  page,
  open,
  shot,
}) => {
  await open("first");
  const panel = page.getByTestId("first-launch");
  await expect(panel).toBeVisible();
  await expect(page.getByTestId("drop-target")).toHaveText("Drop a folder, or run atlas . in a project");
  const rows = panel.getByRole("listitem");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0)).toContainText("small");
  await expect(rows.nth(0)).toContainText("~/src/small");
  await expect(panel.getByRole("button", { name: "Open old-project" })).toHaveAttribute(
    "aria-disabled",
    "true",
  );
  await shot("first-launch");
  if (process.env.CI) await expect(page).toHaveScreenshot("first-launch.png");
});

test("the target highlights while a drag is over the window, and says why a drop was refused", async ({
  page,
  open,
  shot,
}) => {
  await open("first");
  const target = page.getByTestId("drop-target");
  await expect(target).toHaveAttribute("data-hover", "false");
  await setDrop(page, { hover: true, notice: null, noticeCount: 0 });
  await expect(target).toHaveAttribute("data-hover", "true");
  await shot("first-launch-hover");
  if (process.env.CI) await expect(page).toHaveScreenshot("first-launch-hover.png");
  await setDrop(page, { hover: false, notice: "several", noticeCount: 1 });
  await expect(target).toHaveAttribute("data-hover", "false");
  await expect(page.getByTestId("drop-notice")).toHaveText("Drop one folder at a time.");
});

test("keyboard only: focus starts on the first openable row, arrows move, Enter opens it", async ({
  page,
  open,
}) => {
  await open("first");
  const small = page.getByRole("button", { name: "Open small" });
  await expect(small).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("button", { name: "Open tokio" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Forget tokio" })).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("first-launch")).toHaveCount(0);
  await expect(page.getByTestId("status-text")).toContainText("Ready");
});

test("forget takes one row off the list and keeps the focus in it", async ({ page, open }) => {
  await open("first");
  await page.getByRole("button", { name: "Forget tokio" }).click();
  await expect(page.getByRole("button", { name: "Open tokio" })).toHaveCount(0);
  await expect(page.getByTestId("first-launch").getByRole("listitem")).toHaveCount(2);
  await expect(page.getByTestId("first-launch").locator(":focus")).toHaveCount(1);
});

test("an empty repository keeps a compact drop target", async ({ page, open, shot }) => {
  await open("emptyrepo");
  const panel = page.getByTestId("first-launch");
  await expect(panel).toHaveClass(/is-compact/);
  await expect(panel).toContainText("This repository has no files yet.");
  await expect(page.getByTestId("drop-target")).toBeVisible();
  await shot("first-launch-empty-repo");
  if (process.env.CI) await expect(page).toHaveScreenshot("first-launch-empty-repo.png");
});

test("a repository with files has no first-launch panel", async ({ page, open }) => {
  await open("small");
  await expect(page.getByTestId("status-text")).toHaveText("Ready: 3 files");
  await expect(page.getByTestId("first-launch")).toHaveCount(0);
});
