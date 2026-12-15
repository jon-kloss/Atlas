// First open (#367; SDD 11.1, 11.2; decision 0040): the first view, the
// briefing's three lines with the rest folded, and the "Show me around"
// tour from the first stop to the last, lighting its stops on the map.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

// e2eApi.js is built by e2e/vite.e2e.config.ts and shares the app's client.
async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

const briefing = (page: Page) => page.getByTestId("briefing");
const legend = (page: Page) => page.getByRole("group", { name: "Legend" });

test("the first open: Structure lens, three lines, the rest one click away", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("briefing");
  await expect(briefing(page)).toBeVisible();
  // The first view: the Structure lens (no lens numbers in the legend).
  await expect(legend(page).getByText("Structure")).toBeVisible();
  await expect(legend(page).getByTestId("legend-range")).toHaveCount(0);
  // Three lines first; repository text is text.
  await expect(briefing(page).getByRole("region", { name: "What this is" })).toContainText("A small <b>made-up</b> tool");
  await expect(briefing(page).getByRole("region", { name: "Its parts" })).toContainText("6 files in 2 crates.");
  await expect(briefing(page).getByRole("region", { name: "Front door" })).toContainText("app/src/main.rs");
  await expect(briefing(page).getByRole("region", { name: "Landmarks" })).toBeHidden();
  await expect(page.getByRole("button", { name: "Show me around (6 stops, about 3 minutes)" })).toBeVisible();
  await expect(page.getByTestId("tour-offer").getByRole("button", { name: "Skip" })).toBeVisible();
  await shot("briefing-short");
  await briefing(page).getByRole("button", { name: "More about this repository" }).click();
  await expect(briefing(page).getByRole("region", { name: "Landmarks" })).toBeVisible();
  await expect(briefing(page).getByRole("region", { name: "Where the action is" })).toContainText("No git history is stored");
  await shot("briefing-more");
});

test("Show me around: six stops, each lit, and Finish puts the map back", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("briefing");
  await page.getByRole("button", { name: /Show me around/ }).click();
  const card = page.getByTestId("tour-card");
  await expect(card).toContainText("Stop 1 of 6");
  await expect(card.getByRole("heading", { name: "The city" })).toBeFocused();
  await card.getByRole("button", { name: "Next" }).click();
  await expect(card).toContainText("Stop 2 of 6");
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Tour: The front door.");
  await expect(card.getByRole("button", { name: "Show this file" })).toBeVisible();
  await shot("tour-front-door");
  for (let i = 3; i <= 6; i++) {
    await card.getByRole("button", { name: "Next" }).click();
    await expect(card).toContainText(`Stop ${i} of 6`);
  }
  await card.getByRole("button", { name: "Finish" }).click();
  await expect(card).toHaveCount(0);
  expect(await call(page, "return (await api.getSnapshot()).highlight;")).toBeNull();
  expect(await call(page, "return (await api.getFirstOpen()).tour;")).toBe("done");
  await expect(page.getByRole("button", { name: "Show me around again" })).toBeVisible();
});

test("Escape leaves the tour, and the briefing offers to return to the same stop", async ({ page, open }) => {
  await open("briefing");
  await page.getByRole("button", { name: /Show me around/ }).click();
  const card = page.getByTestId("tour-card");
  await card.getByRole("button", { name: "Next" }).click();
  await expect(card).toContainText("Stop 2 of 6");
  await page.keyboard.press("Escape");
  await expect(card).toHaveCount(0);
  await page.getByRole("button", { name: "Return to the tour (stop 2 of 6)" }).click();
  await expect(card).toContainText("Stop 2 of 6");
});
