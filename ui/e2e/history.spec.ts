// The git history read in the background (#443), as the page sees it: the
// status line says while blame is under way, a short history gets its
// notice with the date it goes back to, and the mirrored state carries the
// phase. Counts only: the page never receives an author.
import { expect, test } from "./fixtures";

test("ready says that history is being read, and a short history says how far back it goes", async ({
  page,
  open,
}) => {
  await open("history");
  await expect(page.getByTestId("status-text")).toHaveText(
    "Ready: 120 files, reading history: blame 30 of 90 files",
  );
  // Completeness is unknown until the run ends: no notice yet.
  await expect(page.locator('[data-notice="short-history"]')).toHaveCount(0);
  const state = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const s = await window.__atlasApi.getSnapshot();
    return s.history.phase + " " + s.history.blameDone + "/" + s.history.blameTotal + " " + s.history.generation;
  })()`);
  expect(state).toBe("blaming 30/90 1");
});

test("a shallow history says how far back it goes once it is read", async ({ page, open }) => {
  await open("history-short");
  await expect(page.locator('[data-notice="short-history"]')).toContainText(
    "History is short: it goes back to 2023-11-14.",
  );
});

// The History tab (#503), against the mock's invented authors ("Author A",
// "Author B", "Author C"): totals, authors by lines, the files that change
// together with a file, and a click on one selects it. Names and paths are
// text, never markup.
const select = (page: import("@playwright/test").Page, id: string) =>
  page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.select(${JSON.stringify(id)});
  })()`);

test("the History tab shows commits, authors by lines and files that change together, and a row selects its file", async ({
  page,
  open,
  shot,
}) => {
  await open("history-short");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "History" }).click();
  await expect(inspector.getByTestId("history-summary")).toContainText("Changed 6 times since 14 Nov 2023.");
  await expect(inspector.getByTestId("history-author")).toHaveText(["Author A", "Author B", "Author C"]);
  await expect(inspector.getByTestId("history-shallow")).toContainText("History goes back to 14 Nov 2023 only");
  await expect(inspector.getByTestId("history-blaming")).toHaveCount(0);
  // A file name with markup in it is shown as the text it is.
  const rows = inspector.getByTestId("history-together-row");
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(1)).toContainText("src/<b>not bold</b>.rs");
  await expect(rows.nth(1).locator("b")).toHaveCount(0);
  await shot("history-tab");
  if (process.env.CI) await expect(inspector).toHaveScreenshot("history-tab.png");
  await rows.nth(0).click();
  await expect(inspector.getByTestId("inspector-name")).toHaveText("lib.rs");
  // The tab stays on History for the newly selected file.
  await expect(inspector.getByRole("tab", { name: "History" })).toHaveAttribute("aria-selected", "true");
  await expect(inspector.getByTestId("history-summary")).toContainText("Changed 13 times");
});

test("while blame is read the History tab counts authors by commits", async ({ page, open }) => {
  await open("history");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "History" }).click();
  await expect(inspector.getByTestId("history-blaming")).toBeVisible();
  await expect(inspector.getByTestId("history-authors")).toContainText("commits");
});

test("a folder with no git history says so in the History tab", async ({ page, open }) => {
  await open("nogit");
  await select(page, "0000000000000001");
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "History" }).click();
  await expect(inspector.getByTestId("history-state")).toContainText("no git history");
});
