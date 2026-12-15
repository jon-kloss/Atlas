// Search box faults (#492): the focus goes back to where it was, the box
// clears an open Tools panel, "blue" does not list Blast radius, and the
// empty box shows Landmarks once connections are measured. Screenshots at
// twice the pixel density, both themes.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

test.use({ deviceScaleFactor: 2, viewport: { width: 1280, height: 800 } });

const field = (page: Page) => page.getByRole("combobox", { name: /Search files/ });
const results = (page: Page) => page.getByRole("listbox", { name: "Search results" });
const activeId = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement;
    return el === document.body ? "body" : `${el?.tagName}|${el?.getAttribute("aria-label") ?? el?.textContent ?? ""}`;
  });

async function setTheme(page: Page, theme: "night" | "blueprint") {
  await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.setTheme("${theme}"); })()`);
  await expect(page.locator("html")).toHaveAttribute("data-theme", theme === "night" ? /night|dark/ : /blueprint|light/);
}

test("focus returns to where it was on Escape, Enter and a command", async ({ page, open }) => {
  await open("small");
  for (const finish of ["Escape", "file", "command"] as const) {
    await page.keyboard.press("Tab");
    await page.keyboard.press("Tab");
    const before = await activeId(page);
    expect(before).not.toBe("body");
    await page.keyboard.press("Control+K");
    await expect(field(page)).toBeFocused();
    if (finish === "file") await page.keyboard.type("ma");
    if (finish === "command") await page.keyboard.type("fit");
    await page.keyboard.press(finish === "Escape" ? "Escape" : "Enter");
    await expect(results(page)).toHaveCount(0);
    expect(await activeId(page)).toBe(before);
    // Put the page back to its start for the next round.
    await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  }
});

test("the box clears an open Tools panel, in both themes", async ({ page, open, shot }) => {
  await open("small");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await expect(panel).toBeVisible();
  for (const theme of ["night", "blueprint"] as const) {
    await setTheme(page, theme);
    await page.keyboard.press("Control+K");
    await page.keyboard.type("ma");
    await expect(results(page)).toBeVisible();
    const box = (await page.getByRole("search", { name: "Search" }).boundingBox())!;
    const p = (await panel.boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(p.x + p.width);
    await shot(`search-beside-tools-${theme}`);
    await page.keyboard.press("Escape");
  }
});

test("blue lists Blueprint and not Blast radius", async ({ page, open, shot }) => {
  await open("small");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("blue");
  await expect(results(page).getByRole("option", { name: "Theme: Blueprint" })).toBeVisible();
  await expect(results(page).getByRole("option", { name: /Blast radius/ })).toHaveCount(0);
  await shot("search-blue-night");
});

test("measured connections: the empty box lists Landmarks, in both themes", async ({ page, open, shot }) => {
  await open("linksMeasured");
  for (const theme of ["night", "blueprint"] as const) {
    await setTheme(page, theme);
    await page.keyboard.press("Control+K");
    await expect(results(page).getByRole("group", { name: "Landmarks" })).toBeVisible();
    await expect(page.getByText("The files most of the code depends on")).toBeVisible();
    await shot(`search-landmarks-${theme}`);
    await page.keyboard.press("Escape");
  }
});
