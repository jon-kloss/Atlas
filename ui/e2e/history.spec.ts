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
