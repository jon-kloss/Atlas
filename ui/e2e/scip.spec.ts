// A SCIP index for the open repository (#457), as the page sees it: the
// status area says how many documents were used and how many were stale,
// or why the index was refused, and forgetting it removes the line.
import { expect, test } from "./fixtures";

test("the status area says what the SCIP index gave", async ({ page, open }) => {
  await open("scip");
  const scip = page.getByTestId("status-scip");
  await expect(scip).toHaveText(
    "SCIP: 38 of 40 documents used, 2 stale; 1 file changed since, found by static analysis",
  );
  await expect(page.getByTestId("status-text")).toHaveText("Ready: 120 files");

  // Another file: refused, with the reason.
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.useScipIndex("/elsewhere/other.idx");
  })()`);
  await expect(scip).toHaveText(
    "SCIP not used: the SCIP index is refused: it was made for another repository",
  );
  await expect(scip).toHaveAttribute("data-phase", "refused");

  // Forgotten: no line.
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.useScipIndex(null);
  })()`);
  await expect(scip).toHaveCount(0);
});
