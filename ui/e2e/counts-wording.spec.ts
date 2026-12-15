// Counts that agree and wording that follows the state (#542): the status
// line against the Overview, what is lit against the totals, Tools waiting
// for a pick, the gap under Show code, the confidence tags, the empty and
// error wording and the zoom ladder's tooltips.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

const overviewRow = (page: Page, name: string) =>
  page.getByTestId("repo-overview").locator("dt", { hasText: new RegExp(`^${name}$`) }).locator("xpath=following-sibling::dd[1]");

for (const [scenario, files] of [["big", "30"], ["links", "3"], ["problems-many", "3"]] as const) {
  test(`status and Overview agree on the file count in ${scenario}`, async ({ page, open }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await open(scenario);
    await expect(page.getByTestId("status-text")).toContainText(`Ready: ${files} files`);
    await expect(overviewRow(page, "Files")).toHaveText(files);
  });
}

test("what is lit never counts more districts than the Overview", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("highlight");
  const line = page.getByTestId("legend-highlight");
  await expect(line).toContainText("Lit: 12 files in 3 districts, 1 not on the map");
  await expect(overviewRow(page, "Districts")).toHaveText("3");
  await expect(overviewRow(page, "Files")).toHaveText("18");
});

test("Tools opens with a selection and waits: nothing is lit until a tool is picked", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links");
  await call(page, `await api.select("0000000000000002");`);
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await expect(panel.getByTestId("tools-choose")).toBeVisible();
  await expect(panel.getByTestId("blast-answer")).toHaveCount(0);
  await expect(page.getByTestId("legend-highlight")).toHaveText("");
  await panel.getByRole("radio", { name: "Blast radius" }).check();
  await expect(page.getByTestId("legend-highlight")).toContainText("and what depends on it");
});

test("Show code has the panel's gap and the confidence tags have no underline", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links");
  await call(page, `await api.select("0000000000000001");`);
  const show = page.getByRole("button", { name: "Show code" });
  await expect(show).toBeVisible();
  const gap = await page.evaluate(() => {
    const b = [...document.querySelectorAll("button")].find((x) => x.textContent === "Show code")!;
    const next = b.nextElementSibling!;
    return next.getBoundingClientRect().top - b.getBoundingClientRect().bottom;
  });
  expect(gap).toBeGreaterThanOrEqual(12);
  const tags = page.locator(".connections-confidence[data-confidence]");
  await expect(tags.first()).toBeVisible();
  for (const tag of await tags.all()) {
    const css = await tag.evaluate((e) => {
      const s = getComputedStyle(e);
      return { border: s.borderBottomWidth, deco: s.textDecorationLine };
    });
    expect(css).toEqual({ border: "0px", deco: "none" });
  }
  await shot("overview-gap-and-tags");
});

test("the error scenario's legend, Overview and notice agree that there is no index yet", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("error");
  await expect(page.getByRole("group", { name: "Legend" })).toContainText("No colours: indexing stopped");
  await expect(page.getByTestId("inspector-empty")).toHaveText(/before an index was ready/);
  await expect(page.getByRole("alert")).toContainText("If an earlier index exists");
});

test("the empty state says to open a repository, in the legend too", async ({ page, open }) => {
  await open("empty");
  await expect(page.getByRole("group", { name: "Legend" })).toContainText("Open a repository to see colours here.");
});

test("each zoom level button names its level in plain words and a skipped one says why", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  const ladder = page.getByRole("list", { name: "Zoom level" });
  const buttons = ladder.getByRole("button");
  await expect(buttons).toHaveCount(5);
  await expect(buttons.nth(0)).toHaveAttribute("title", /^Level 1, Systems: not available\. This project is small/);
  await expect(buttons.nth(0)).toBeDisabled();
  await expect(buttons.nth(2)).toHaveAttribute("title", "Level 3, Files: one building for each file");
  await expect(buttons.nth(4)).toHaveAttribute("title", "Level 5, Code: the source text itself");
});
