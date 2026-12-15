// Bug #609, in the briefing scenario: the Return bar brings the tour card
// back in one click, a search set kept before the tour comes back when the
// tour (or a tool it handed off to) lets go of the map, and the search and
// map hand-offs leave the focus on the way back to the tour.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const lit = (page: Page) => page.getByTestId("legend-highlight");
const card = (page: Page) => page.getByTestId("tour-card");
const showMeAround = (page: Page) => page.getByRole("button", { name: /Show me around|Return to the tour/ }).first();

async function keepSearch(page: Page) {
  await page.keyboard.press("Control+K");
  await page.keyboard.type("store");
  // "store" is the Data storage topic; the briefing files match it Likely or better (#521 mock).
  await expect(page.getByRole("group", { name: /^(Strong|Likely) matches$/ }).getByRole("option").first()).toBeVisible();
  await page.keyboard.press("Shift+Enter");
  await expect(lit(page)).toContainText("store (topic)");
  return (await legendLit(page).textContent()) ?? "";
}

const legendLit = (page: Page) => page.getByRole("group", { name: "Legend" }).getByText(/^Lit: \d+ files?/).first();

async function toStop(page: Page, n: number) {
  for (let i = 1; i < n; i++) await card(page).getByRole("button", { name: "Next" }).click();
  await expect(card(page)).toContainText(`Stop ${n} of 6`);
}

test("Return to the tour shows the tour card at the same stop, in one click", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("briefing");
  await showMeAround(page).click();
  await toStop(page, 2);
  await card(page).getByRole("button", { name: "Show this file" }).click();
  await page.getByRole("button", { name: "Return to the tour (stop 2 of 6)" }).click();
  await expect(card(page)).toContainText("Stop 2 of 6");
  await expect(card(page).getByRole("heading", { name: "The front door" })).toBeFocused();
});

for (const how of ["Close tour", "Escape", "Finish"] as const) {
  test(`the kept search set comes back after the tour closes by ${how}`, async ({ page, open }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await open("briefing");
    const kept = await keepSearch(page);
    await showMeAround(page).click();
    await toStop(page, 2);
    await expect(lit(page)).toContainText("Tour: The front door");
    if (how === "Escape") await page.keyboard.press("Escape");
    else if (how === "Finish") {
      for (let i = 2; i < 6; i++) await card(page).getByRole("button", { name: "Next" }).click();
      await card(page).getByRole("button", { name: "Finish" }).click();
    } else await card(page).getByRole("button", { name: how }).click();
    await expect(card(page)).toHaveCount(0);
    await expect(lit(page)).toContainText("store (topic)");
    await expect(legendLit(page)).toHaveText(kept);
  });
}

test("the kept search set comes back after a paused tour's Blast radius closes", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("briefing");
  await keepSearch(page);
  await showMeAround(page).click();
  await toStop(page, 4);
  await card(page).getByRole("button", { name: "What depends on this" }).click();
  await expect(lit(page)).toContainText("Blast radius");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
  await expect(lit(page)).toContainText("store (topic)");
});

test("Escape out of the search hand-off puts the focus on the way back to the tour", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("briefing");
  await showMeAround(page).click();
  await toStop(page, 5);
  await card(page).getByRole("button", { name: "Find something" }).click();
  await expect(page.getByRole("combobox")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Return to the tour (stop 5 of 6)" })).toBeFocused();
});

test("Explore the map puts the focus on the way back to the tour", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("briefing");
  await showMeAround(page).click();
  await card(page).getByRole("button", { name: "Explore the map" }).click();
  await expect(card(page)).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Return to the tour (stop 1 of 6)" })).toBeFocused();
});

for (const theme of ["night", "blueprint"] as const) {
  const shell = (page: Page) =>
    page.addInitScript((t) => {
      (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { layout: "overlay", region: "full", theme: t };
    }, theme);

  test(`${theme}: a narrowed search box ends its placeholder with an ellipsis at 1024x700`, async ({ page, open, shot }) => {
    await shell(page);
    await page.setViewportSize({ width: 1024, height: 700 });
    await open("briefing");
    await showMeAround(page).click();
    await toStop(page, 2);
    // A selection puts the breadcrumb in the identity bar and narrows the box.
    await card(page).getByRole("button", { name: "Show this file" }).click();
    await expect(page.getByTestId("tour-return")).toBeVisible();
    const input = page.getByRole("combobox");
    await expect(input).toHaveCSS("text-overflow", "ellipsis");
    await shot(`search-narrow-${theme}`);
  });

  test(`${theme}: a git repository with no files shows no units and no git notice`, async ({ page, open, shot }) => {
    await shell(page);
    await page.setViewportSize({ width: 1280, height: 800 });
    await open("briefing-empty");
    await expect(page.getByTestId("briefing")).toBeVisible();
    const legend = page.getByRole("group", { name: "Legend" });
    await expect(legend).toContainText("Structure");
    await expect(legend.locator(".legend-chip, .legend-swatch")).toHaveCount(0);
    await expect(page.getByText("Not a git repository", { exact: false })).toHaveCount(0);
    await shot(`briefing-empty-${theme}`);
  });
}
