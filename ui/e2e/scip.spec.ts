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

test("the search box asks for a SCIP index path and uses it", async ({ page, open }) => {
  await open("links");
  await expect(page.getByTestId("status-scip")).toHaveCount(0);
  await page.keyboard.press("Control+K");
  const field = page.getByRole("combobox", { name: /Search files/ });
  await expect(field).toBeFocused();
  await page.keyboard.type("scip");
  const results = page.getByRole("listbox", { name: "Search results" });
  await results.getByRole("option", { name: /Use a SCIP index/ }).click();
  // The row asked for the path: the box stays open with "scip " in it.
  await expect(field).toHaveValue("scip ");
  await page.keyboard.type("/repos/app/index.scip");
  await results.getByRole("option", { name: "Use SCIP index: /repos/app/index.scip" }).click();
  await expect(page.getByTestId("status-scip")).toHaveText("SCIP: 8 of 10 documents used, 2 stale");
});
