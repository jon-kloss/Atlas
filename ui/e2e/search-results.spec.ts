// Search results (#521): one count of matches, the kept set shown and read
// out in the docked rail, the docked field keeps its height, one "Nothing
// matches.", Enter on a text hit opens the code at its line, the list clear
// of the map corner, row names with separators, chips that show their state,
// and the realistic mock scenarios (`search`, `text-not-ready`).
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const field = (page: Page) => page.getByRole("combobox", { name: /Search files/ });
const results = (page: Page) => page.getByRole("listbox", { name: "Search results" });
const status = (page: Page) => page.locator(".search-status");

async function run<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

async function docked(page: Page) {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked",
      region: "rail",
      reason: "forced",
      detail: "--layout docked",
      notice: false,
    };
  });
}

test("one count of matches, and the kept count is the legend's", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("big");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:file");
  await expect(results(page).getByText("Show all: 22 more")).toBeVisible();
  await expect(status(page)).toHaveText("30 results");
  await shot("results-count-text");
  await results(page).getByText("Show all: 22 more").click();
  await expect(results(page).getByRole("option")).toHaveCount(30);
  await expect(status(page)).toHaveText("30 results");

  await page.keyboard.press("Shift+Enter");
  const legend = page.getByTestId("legend-highlight");
  await expect(legend).toContainText("Lit: 30 files");
  await expect(page.getByTestId("search-kept").getByRole("status")).toHaveText("Kept 30 files lit on the map.");
});

test("text: with no hits says Nothing matches once", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:zzzzqq");
  await expect(status(page)).toHaveText("Nothing matches.");
  await expect(page.getByText("Nothing matches.")).toHaveCount(1);
});

test("Enter on a text hit opens the Code tab at the hit's first line", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:main");
  const first = results(page).getByRole("group", { name: "Text" }).getByRole("option").first();
  await expect(first).toContainText("line 10");
  // The active row's name has its parts and the matched line, with separators.
  await page.keyboard.press("ArrowDown");
  const active = await field(page).getAttribute("aria-activedescendant");
  await expect(page.locator(`[id="${active}"]`)).toHaveAttribute(
    "aria-label",
    "main, Symbol, src/main.rs, line 10: pub fn main(config: &Config) -> Result<()> {",
  );
  await page.keyboard.press("Enter");
  await expect(results(page)).toHaveCount(0);
  await expect(page.getByRole("tab", { name: "Code" })).toHaveAttribute("aria-selected", "true");
  const code = page.getByTestId("code-tab");
  await expect(code).toContainText("src/main.rs");
  await expect(code.locator(".cm-lineNumbers .cm-gutterElement", { hasText: /^10$/ })).toBeVisible();
  // Enter on a result leaves the placeholder (#492).
  await expect(field(page)).toHaveValue("");
  await shot("results-text-hit-code");
});

test("1024x700: the open list stays clear of the minimap and legend", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  await open("big");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("file");
  await expect(results(page).getByRole("group", { name: "Files" })).toBeVisible();
  const popup = await page.locator(".search-popup").boundingBox();
  const corner = await page.getByLabel("Minimap and legend").boundingBox();
  expect(popup && corner).toBeTruthy();
  const overlapsSideways = popup!.x < corner!.x + corner!.width && popup!.x + popup!.width > corner!.x;
  if (overlapsSideways) expect(popup!.y + popup!.height).toBeLessThanOrEqual(corner!.y);
  // The list scrolls instead.
  expect(await page.locator(".search-popup").evaluate((e) => e.scrollHeight > e.clientHeight)).toBe(true);
  await shot("results-1024-night");
  await run(page, `await api.setTheme("blueprint");`);
  await shot("results-1024-blueprint");
});

test("kind chips: each toggles with aria-pressed and a check mark", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("search");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:config");
  await expect(results(page).getByRole("group", { name: "Text" })).toBeVisible();
  for (const name of ["Code", "Comments", "Strings"]) {
    const chip = page.getByRole("button", { name, exact: true });
    await expect(chip).toHaveAttribute("aria-pressed", "false");
    await expect(chip.locator(".search-chip-check")).toBeHidden();
    await chip.click();
    await expect(chip).toHaveAttribute("aria-pressed", "true");
    await expect(chip.locator(".search-chip-check")).toBeVisible();
    if (name === "Comments") await shot("results-chip-comments-on");
    await chip.click();
    await expect(chip).toHaveAttribute("aria-pressed", "false");
  }
  await field(page).fill("tests");
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toBeVisible();
  for (const name of ["Strong", "Likely", "Mentioned"]) {
    const chip = page.getByRole("button", { name, exact: true });
    await chip.click();
    await expect(chip).toHaveAttribute("aria-pressed", "true");
    await chip.click();
    await expect(chip).toHaveAttribute("aria-pressed", "false");
  }
  await page.getByRole("button", { name: "Strong", exact: true }).click();
  await run(page, `await api.setTheme("blueprint");`);
  await shot("results-chip-strong-on-blueprint");
});

test("the search mock: a slow topic shows the waiting line, big groups, reasons, not a topic", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("search");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("tests");
  await expect(page.getByText("Looking for related files…")).toBeVisible();
  await expect(page.getByText("Topic: Tests")).toBeVisible();
  await expect(page.getByText("Looking for related files…")).toHaveCount(0);
  const strong = results(page).getByRole("group", { name: "Strong matches" });
  await expect(strong.getByRole("option").first()).toContainText("test file");
  await expect(strong.getByRole("option").first()).toContainText(/more reasons?/);
  await expect(status(page)).toHaveText(/More than [\d,]+ results/);
  await shot("results-topic-tests");

  await field(page).fill("config");
  const likely = results(page).getByRole("group", { name: "Likely matches" });
  await expect(likely.getByRole("option").first()).toContainText(/line \d+/);
  await expect(likely.getByRole("option").first()).toContainText(/×\d/);
  await shot("results-topic-config");

  await field(page).fill("walker");
  await expect(page.getByText('"walker" is not a topic: files that use the word.')).toBeVisible();
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toHaveCount(0);
  await expect(results(page).getByRole("group", { name: "Mentioned" })).toBeVisible();

  await field(page).fill("zzqx");
  await expect(status(page)).toHaveText("Nothing matches.");
  await expect(page.getByText("is not a topic")).toHaveCount(0);

  await field(page).fill("text:search");
  const row = results(page).getByRole("group", { name: "Text" }).getByRole("option").first();
  await expect(row.locator(".search-line")).toHaveCount(3);
  await shot("results-text-lines");
});

test("text-not-ready: text: says the index is not there yet, once", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("text-not-ready");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:config");
  await expect(page.getByText("Text search is ready when the text index is. Names and topics still work.")).toBeVisible();
  await expect(page.getByText(/no text index/)).toBeVisible();
  await expect(page.getByText("Nothing matches.")).toHaveCount(0);
  await shot("results-text-not-ready");
});

test("docked rail: the field keeps its height, the list scrolls, the kept set is shown and read out", async ({ page, open, shot }) => {
  await docked(page);
  await page.setViewportSize({ width: 72, height: 800 });
  await open("search");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Search" }).click();
  await page.setViewportSize({ width: 400, height: 800 });
  await expect(field(page)).toBeFocused();
  const before = (await page.locator(".search-field").boundingBox())!.height;
  await page.keyboard.type("config");
  await expect(results(page).getByRole("group", { name: "Likely matches" })).toBeVisible();
  const after = (await page.locator(".search-field").boundingBox())!.height;
  expect(after).toBe(before);
  expect(after).toBeGreaterThanOrEqual(40);
  expect(await page.locator(".search-popup").evaluate((e) => e.scrollHeight > e.clientHeight)).toBe(true);
  await shot("results-docked-400-night");

  await page.keyboard.press("Shift+Enter");
  await page.setViewportSize({ width: 72, height: 800 });
  const kept = page.getByRole("group", { name: "Kept search results" });
  await expect(kept).toContainText("config (topic)");
  await expect(kept).toContainText(/[\d,]+ files lit/);
  await expect(page.getByTestId("search-kept").getByRole("status")).toHaveText(/Kept [\d,]+ files lit on the map\./);
  await shot("results-docked-kept-night");
  await run(page, `await api.setTheme("blueprint");`);
  await shot("results-docked-kept-blueprint");
  await kept.getByRole("button", { name: "Clear the kept search results" }).click();
  await expect(kept).toHaveCount(0);
  expect(await run<unknown>(page, "return (await api.getSnapshot()).highlight;")).toBeNull();
});

test("a chip that lists nothing says so; Tab out and Shift+Tab back keeps the query and results", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("search");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("tests");
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toBeVisible();
  await page.getByRole("button", { name: "Likely", exact: true }).click();
  await expect(page.getByTestId("search-chip-empty")).toHaveText("No Likely matches.");
  await shot("results-chip-empty");
  await page.getByRole("button", { name: "Likely", exact: true }).click();

  // Tab through the chips, the export controls and out, then back.
  await field(page).focus();
  for (let i = 0; i < 4; i++) await page.keyboard.press("Tab");
  await expect(page.getByRole("combobox", { name: "List to export" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Export CSV" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Export JSON" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(results(page)).toHaveCount(0);
  await page.keyboard.press("Shift+Tab");
  await expect(field(page)).toBeFocused();
  await expect(field(page)).toHaveValue("tests");
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toBeVisible();
});

test("immediate keyboard return beats the pending search pill clear (#622)", async ({ page, open }) => {
  await open("search");
  await page.keyboard.press("Control+K");
  await field(page).fill("tests");
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toBeVisible();
  // Return as soon as focus leaves the box, before the next frame.
  await field(page).evaluate((input) => {
    const next = document.createElement("button");
    document.body.append(next);
    next.addEventListener("focus", () => queueMicrotask(() => {
      input.focus();
      next.remove();
    }), { once: true });
    next.focus();
  });
  await expect(field(page)).toBeFocused();
  await expect(field(page)).toHaveValue("tests");
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toBeVisible();
});

test("docked: Ctrl+End keeps the field's height; Tab out keeps the box; a chosen row's query comes back", async ({ page, open, shot }) => {
  await docked(page);
  await page.setViewportSize({ width: 400, height: 800 });
  await open("search");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Search" }).click();
  await page.keyboard.type("config");
  await expect(results(page).getByRole("group", { name: "Likely matches" })).toBeVisible();
  await page.keyboard.press("Control+End");
  const box = (await page.locator(".search-field").boundingBox())!;
  expect(box.height).toBeGreaterThanOrEqual(40);
  expect(box.y).toBeGreaterThanOrEqual(0);
  await shot("results-docked-ctrl-end");

  // Tab past the last chip and export controls leaves the webview: the box and its results stay.
  for (let i = 0; i < 4; i++) await page.keyboard.press("Tab");
  await expect(page.getByRole("combobox", { name: "List to export" })).toBeFocused();
  for (let i = 0; i < 3; i++) await page.keyboard.press("Tab");
  await expect(results(page).getByRole("group", { name: "Likely matches" })).toBeVisible();
  await page.keyboard.press("Shift+Tab");
  await expect(page.getByRole("button", { name: "Export JSON" })).toBeFocused();
  for (let i = 0; i < 3; i++) await page.keyboard.press("Shift+Tab");
  await expect(page.getByRole("button", { name: "Mentioned", exact: true })).toBeFocused();

  // Choose a row: the box closes; reopened, it holds the query again.
  await results(page).getByRole("option").first().click();
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Search" }).click();
  await expect(field(page)).toHaveValue("config");
  await expect(results(page).getByRole("option").first()).toBeVisible();
});
