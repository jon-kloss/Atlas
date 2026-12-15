// The search box (#466, SDD 10 and 17.1): Ctrl+K opens it at top centre, the
// empty box lists the landmarks, typing lists files, symbols and commands,
// the arrow keys preview on the map, Enter flies there, and a command runs.
// In the docked layout the box opens in the rail column.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const field = (page: Page) => page.getByRole("combobox", { name: /Search files/ });
const results = (page: Page) => page.getByRole("listbox", { name: "Search results" });

async function snapshot<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

test("Ctrl+K, landmarks, typing, preview and Enter", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  const box = page.getByRole("search", { name: "Search" });
  await expect(box).toBeVisible();
  // Top centre, as near the middle as the identity bar and the inspector allow.
  const at = await box.boundingBox();
  const inspector = await page.getByLabel("Inspector", { exact: true }).boundingBox();
  expect(at && inspector && at.y < 40 && at.x + at.width <= inspector.x - 12).toBe(true);
  await shot("search-closed");

  await page.keyboard.press("Control+K");
  await expect(field(page)).toBeFocused();
  // The small mock's connections are not measured: the top-ranked files are
  // listed as Files, not Landmarks (sign-off on #466).
  await expect(results(page).getByRole("group", { name: "Files" })).toBeVisible();
  await expect(page.getByText("Try a file or symbol name")).toBeVisible();
  await shot("search-empty");

  await page.keyboard.type("ma");
  await expect(results(page).getByRole("group", { name: "Files" }).getByRole("option")).toHaveCount(1);
  await expect(results(page).getByRole("group", { name: "Symbols" })).toBeVisible();
  await page.keyboard.press("ArrowDown");
  await expect(results(page).getByRole("option").first()).toHaveAttribute("aria-selected", "true");
  // The preview is the hover highlight.
  await expect.poll(() => snapshot<string | null>(page, "return (await api.getSnapshot()).hover?.id ?? null;")).toBe("0000000000000001");
  await shot("search-typed");

  await page.keyboard.press("Enter");
  await expect(results(page)).toHaveCount(0);
  await expect.poll(() => snapshot<string | null>(page, "return (await api.getSnapshot()).selection?.id ?? null;")).toBe("0000000000000001");
  expect(await snapshot<string | null>(page, "return (await api.getSnapshot()).location.file?.id ?? null;")).toBe("0000000000000001");
  // The preview ended with the box.
  expect(await snapshot<string | null>(page, "return (await api.getSnapshot()).hover?.id ?? null;")).toBeNull();

  // Nothing is kept lit, so the pill is back to its placeholder (#492); the
  // box lists the query under Recent searches.
  await expect(field(page)).toHaveValue("");
  await page.keyboard.press("Control+K");
  await expect(field(page)).toHaveValue("");
  await expect(results(page).getByRole("group", { name: "Recent searches" })).toContainText("ma");
  await page.getByRole("button", { name: "Clear recent searches" }).click();
  await expect(results(page).getByRole("group", { name: "Recent searches" })).toHaveCount(0);
  await expect(field(page)).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(results(page)).toHaveCount(0);
});

test("a command runs from the box, and names that look like HTML stay text", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("not bold");
  const row = results(page).getByRole("option").first();
  await expect(row).toContainText("<b>not bold</b>.rs");
  await expect(row.locator("b")).toHaveCount(0);

  await field(page).fill("blue");
  await expect(results(page).getByRole("option", { name: "Theme: Blueprint" })).toBeVisible();
  await page.keyboard.press("Enter");
  await expect.poll(() => snapshot<string>(page, "return (await api.getSnapshot()).theme;")).toBe("blueprint");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("route:/users");
  await expect(page.getByText("Searching with route: arrives with a later milestone.")).toBeVisible();
  await shot("search-later-blueprint");
});

test("docked: the rail's Search button opens the box in the rail column", async ({ page, open, shot }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      layout: "docked",
      region: "rail",
      reason: "forced",
      detail: "--layout docked",
      notice: false,
    };
  });
  await page.setViewportSize({ width: 72, height: 752 });
  await open("small");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Search" }).click();
  // Rust widens the webview as it does for a tool panel.
  await page.setViewportSize({ width: 352, height: 752 });
  await expect(field(page)).toBeFocused();
  await page.keyboard.type("lib");
  await expect(results(page).getByRole("option").first()).toContainText("lib.rs");
  const panel = await page.getByLabel("Tool panel").boundingBox();
  const railBox = await rail.boundingBox();
  expect(panel && railBox && panel.x >= railBox.x + railBox.width - 1).toBe(true);
  await shot("search-docked-rail");
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
});

test("text: and a plain word list their evidence, and Shift+Enter keeps the set lit until Esc (#485)", async ({ page, open }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("small");
  await page.keyboard.press("Control+K");
  await page.keyboard.type("text:main");
  const text = results(page).getByRole("group", { name: "Text" });
  await expect(text.getByRole("option").first()).toContainText("line 10");

  // "main" is no topic: its own word is searched, Likely and Mentioned only (#521).
  await page.keyboard.press("Control+A");
  await page.keyboard.type("main");
  const likely = results(page).getByRole("group", { name: "Likely matches" });
  await expect(likely.getByRole("option").first()).toContainText("file name has main");
  await expect(results(page).getByRole("group", { name: "Strong matches" })).toHaveCount(0);

  await page.keyboard.press("Shift+Enter");
  await expect(results(page)).toHaveCount(0);
  const legend = page.getByTestId("legend-highlight");
  await expect(legend).toContainText("main (topic)");
  await expect(legend).toContainText("Lit:");

  // Esc with the box closed puts it out.
  await page.keyboard.press("Escape");
  await expect(legend).toHaveAttribute("data-active", "false");
});
