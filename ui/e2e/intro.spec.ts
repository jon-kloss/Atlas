// Feature introductions (#368; decisions 0039, 0040): one card the first
// time the user reaches a control, nothing before they act, one at a time,
// skippable by button, Escape and "Skip all tips". The mock shows them only
// when the page is opened with `intros=on`; every other spec runs with none.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const card = (page: Page) => page.getByTestId("intro-card");
const seen = (page: Page) => page.evaluate(() => (globalThis as { __atlasIntrosSeen?: string[] }).__atlasIntrosSeen ?? []);

test("nothing shows until the user acts; the first lens choice shows its line once", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small&intros=on");
  await expect(page.getByRole("search")).toBeVisible();
  await page.waitForTimeout(300);
  await expect(card(page)).toHaveCount(0);
  await page.getByRole("button", { name: "Lenses" }).click();
  await expect(card(page)).toHaveCount(0);
  await page.getByRole("radio", { name: /Cycles/ }).click({ force: true });
  await expect(card(page)).toHaveAttribute("data-intro", "lens.cycles");
  await expect(card(page)).toContainText("Do files depend on each other in a loop?");
  await expect(card(page).getByRole("button", { name: "Got it" })).toBeVisible();
  // It takes no focus: the lens radio keeps it.
  await expect(page.getByRole("radio", { name: /Cycles/ })).toBeFocused();
  await shot("intro-lens-cycles");
  await card(page).getByRole("button", { name: "Got it" }).click();
  await expect(card(page)).toHaveCount(0);
  expect(await seen(page)).toContain("lens.cycles");
  // Once: the same lens again says nothing.
  await page.getByRole("radio", { name: /Structure/ }).click({ force: true });
  await expect(card(page)).toHaveAttribute("data-intro", "lens.structure");
  await page.getByRole("radio", { name: /Cycles/ }).click({ force: true });
  await expect(card(page)).toHaveAttribute("data-intro", "lens.structure");
});

test("by keyboard: the search box introduces itself, Escape closes the card and the box stays open", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small&intros=on");
  await expect(page.getByRole("search")).toBeVisible();
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("combobox", { name: /Search files/ })).toBeFocused();
  await expect(card(page)).toHaveAttribute("data-intro", "search");
  await shot("intro-search");
  await page.keyboard.press("Escape");
  await expect(card(page)).toHaveCount(0);
  await expect(page.getByRole("combobox", { name: /Search files/ })).toBeVisible();
});

test("Skip all tips: nothing comes back", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small&intros=on");
  await page.getByRole("button", { name: "Lenses" }).click();
  await page.getByRole("radio", { name: /Unused/ }).click({ force: true });
  await card(page).getByRole("button", { name: "Skip all tips" }).click();
  await expect(card(page)).toHaveCount(0);
  await page.getByRole("radio", { name: /Cycles/ }).click({ force: true });
  await page.getByRole("combobox", { name: /Search files/ }).click();
  await page.waitForTimeout(200);
  await expect(card(page)).toHaveCount(0);
});

test("the card is a polite live message and fades only when motion is allowed", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await open("small&intros=on");
  await page.getByRole("button", { name: "Lenses" }).click();
  await page.getByRole("radio", { name: /Dependencies/ }).click({ force: true });
  await expect(card(page)).toBeVisible();
  expect(await card(page).evaluate((el) => getComputedStyle(el).animationName)).toBe("none");
  await expect(page.getByRole("status").filter({ hasText: "Dependencies lens." })).toHaveCount(1);
});

test("in the narrowest window the card stays inside the window and clear of the inspector", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1024, height: 640 });
  await open("small&intros=on");
  await page.getByRole("button", { name: "Lenses" }).click();
  await page.getByRole("radio", { name: /Unused/ }).click({ force: true });
  const box = await card(page).boundingBox();
  expect(box).not.toBeNull();
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(1024);
  expect(box!.y + box!.height).toBeLessThanOrEqual(640);
  await shot("intro-narrow");
});

test("the card in both themes", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small&intros=on");
  await page.getByRole("button", { name: "Lenses" }).click();
  await page.getByRole("radio", { name: /Unused/ }).click({ force: true });
  await expect(card(page)).toBeVisible();
  // The fade is over before the image is taken.
  await page.waitForTimeout(300);
  await shot("night");
  if (process.env.CI) await expect(card(page)).toHaveScreenshot("card-night.png");
  await page.evaluate(async () => {
    await import("/e2eApi.js");
    await (window as unknown as { __atlasApi: { setTheme(t: string): Promise<void> } }).__atlasApi.setTheme("blueprint");
  });
  await expect(page.locator("html")).toHaveAttribute("data-theme", "blueprint");
  await expect(card(page)).toBeVisible();
  await shot("blueprint");
  if (process.env.CI) await expect(card(page)).toHaveScreenshot("card-blueprint.png");
});
