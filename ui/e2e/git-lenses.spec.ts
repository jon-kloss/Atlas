// The Git lenses (#558): Churn, Age, Owners and Knowledge risk in the
// Lenses panel and the legend, over the mock, with invented authors only
// (personal data: docs/plan/m2-interface.md). The legend says when there is
// no git history, while blame is read, and how far back a shallow clone
// goes. The time window's control is story 17's (#560); here the command
// and its state are exercised.
import { expect, test } from "./fixtures";

const legend = (page: import("@playwright/test").Page) => page.getByRole("group", { name: "Legend" });
const api = (page: import("@playwright/test").Page, call: string) =>
  page.evaluate(`(async () => { await import("/e2eApi.js"); return await window.__atlasApi.${call}; })()`);

test("the Git lenses are in the panel; Owners names invented authors; a shallow clone says how far back", async ({
  page,
  open,
  shot,
  problems,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("history-short");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Lenses" }).click();
  const panel = page.getByLabel("Tool panel");
  for (const name of ["Churn", "Age", "Owners", "Knowledge risk"]) {
    await expect(panel.getByRole("radio", { name: new RegExp(name) })).toBeVisible();
  }
  await panel.getByRole("radio", { name: /Owners/ }).click();
  await expect(legend(page).getByText("Colour shows the person with the most lines in a file, by blame.")).toBeVisible();
  for (const name of ["Author A", "Author B", "Author C", "Others", "Not blamed"]) {
    await expect(legend(page).getByText(name, { exact: false }).first()).toBeVisible();
  }
  await expect(legend(page)).not.toContainText("@");
  await shot("lenses-owners-night");

  await panel.getByRole("radio", { name: /Churn/ }).click();
  await expect(legend(page).getByTestId("legend-history")).toHaveText(
    "History goes back to 2023-11-14 only (a shallow clone): older changes are not counted.",
  );
  // The window is state the control (#560) reads and sets.
  await api(page, `setTimeWindow("all")`);
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (window as unknown as { __atlasStore: { getState(): { mirror: { timeWindow: string } } } }).__atlasStore.getState()
            .mirror.timeWindow,
      ),
    )
    .toBe("all");
  await expect(legend(page).getByText("Colour shows how many commits changed a file in the time window.")).toBeVisible();
  await shot("lenses-churn-shallow-night");
  expect(problems.list).toEqual([]);
});

test("outside a Git repository the Git lenses need git history; blame lenses wait for blame", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("nogit");
  await api(page, `setLens("age")`);
  await expect(legend(page).getByTestId("legend-history")).toContainText("Needs git history");

  await open("history");
  await api(page, `setLens("knowledgeRisk")`);
  await expect(legend(page).getByTestId("legend-history")).toHaveText(
    "Reading who wrote each line: 30 of 90 files so far.",
  );
  await api(page, `setLens("churn")`);
  await expect(legend(page).getByTestId("legend-history")).toHaveCount(0);
});
