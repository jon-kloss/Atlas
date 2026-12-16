// The Tools panel and Blast radius (#449): open Tools from the rail, select
// a file, read what depends on it by depth and district, change the depth
// and the Possible toggle from the keyboard, see the legend say what is lit,
// fly to a row, and close the panel to put the plain lens back. The mock's
// connections are in ui/src/api/mock/links.ts.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

// e2eApi.js is built by e2e/vite.e2e.config.ts and shares the app's client.
async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

const legend = (page: Page) => page.getByRole("group", { name: "Legend" });

test("Blast radius answers for the selection, by depth, lit on the map", async ({ page, open, shot }, info) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await expect(rail.getByRole("button")).toHaveText(["Lenses", "Tools"]);

  const tools = rail.getByRole("button", { name: "Tools" });
  await tools.focus();
  await page.keyboard.press("Enter");
  const panel = page.getByLabel("Tool panel");
  // Nothing runs until a tool is picked (#542).
  await expect(panel.getByRole("radio", { name: "Blast radius" })).not.toBeChecked();
  await panel.getByRole("radio", { name: "Blast radius" }).check();
  await expect(panel.getByText(/Select a file, symbol or folder/)).toBeVisible();
  // The links scenario is following a change on disk: the panel says so.
  await expect(panel.getByTestId("blast-links")).toHaveText(/may be out of date/);

  // Select the third file: only a Possible edge points at it.
  const ids = ["0000000000000001", "0000000000000002", "0000000000000003"];
  const started = Date.now();
  await call(page, `await api.select("${ids[2]}");`);
  const answer = panel.getByTestId("blast-answer");
  await expect(answer.locator(".blast-summary")).toHaveText("Nothing depends on this, within 2 layers.");
  info.annotations.push({ type: "panel time", description: `${Date.now() - started} ms from select to answer (mock)` });
  await expect(legend(page).getByTestId("legend-highlight")).toHaveText("");

  // Possible on, from the keyboard: two files in two layers.
  const possible = panel.getByRole("checkbox", { name: "Include Possible connections" });
  await possible.focus();
  await page.keyboard.press("Space");
  await expect(answer.locator(".blast-summary")).toHaveText("2 files in 1 district depend on this, within 2 layers.");
  await expect(panel.getByRole("list", { name: "By depth" }).getByRole("listitem")).toHaveText([/Direct\s*1/, /Depth 2\s*1/]);
  await expect(panel.getByTestId("blast-grain")).toContainText("Between files");
  await expect(panel.getByTestId("blast-grain")).toContainText("Possible connections included.");
  // The legend says what the tool lit; the name is text, not markup.
  const line = legend(page).getByTestId("legend-highlight");
  await expect(line).toContainText("Blast radius: <b>not bold</b>.rs and what depends on it, depth 2");
  await expect(line).toContainText("Lit: 3 files");
  await shot("tools-blast-night");

  // Depth 1 with the arrow keys: the direct dependant only.
  const two = panel.getByRole("radio", { name: "2 layers" });
  await two.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(panel.getByRole("radio", { name: "1, direct dependants only" })).toBeChecked();
  await expect(answer.locator(".blast-summary")).toHaveText("1 file in 1 district depends on this, directly.");
  await expect(line).toContainText("depth 1");

  // A row flies to its file and keeps the selection.
  await panel.getByRole("button", { name: "Fly to src/main.rs" }).click();
  await expect.poll(() => call<string>(page, "return (await api.getSnapshot()).selection.id;")).toBe(ids[2]);

  // Closing the panel ends the tool's set; the focus on the selection (#536)
  // is lit again, and the plain lens comes back once it is cleared.
  await tools.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
  await expect(line).toHaveText("");
  await expect(legend(page).getByTestId("legend-focus")).toBeVisible();
  await call(page, "await api.clearSelection();");
  await expect(legend(page).getByTestId("legend-focus")).toHaveCount(0);
  expect(await call(page, "return (await api.getSnapshot()).highlight;")).toBeNull();
});

test("Blast radius in Blueprint, in the docked rail", async ({ page, open, shot }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
      theme: "blueprint",
      layout: "docked",
      region: "rail",
      reason: "forced",
      detail: "--layout docked",
      notice: false,
    };
  });
  // The rail column's webview: the rail and the open tool's panel.
  await page.setViewportSize({ width: 400, height: 800 });
  await open("links");
  await call(page, `await api.select("0000000000000001");`);
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await panel.getByRole("radio", { name: "Blast radius" }).check();
  await expect(panel.getByTestId("blast-answer").locator(".blast-summary")).toHaveText(
    "1 file in 1 district depends on this, within 2 layers.",
  );
  await expect(panel.getByRole("button", { name: "Fly to src/lib.rs" })).toBeVisible();
  await shot("tools-blast-blueprint-docked");
});

for (const theme of ["night", "blueprint"] as const) {
  test(`Export buttons are themed, a long saved path wraps, a failure looks like one (${theme}, docked)`, async ({ page, open }) => {
    await page.addInitScript((t) => {
      (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
        theme: t,
        layout: "docked",
        region: "rail",
        reason: "forced",
        detail: "--layout docked",
        notice: false,
      };
    }, theme);
    await page.setViewportSize({ width: 400, height: 800 });
    await open("links");
    await call(page, `await api.select("0000000000000001");`);
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Blast radius" }).check();
    const csv = panel.getByRole("button", { name: "Export CSV" });
    await expect(csv).toBeVisible();
    // Not the browser's grey button: transparent, with the page's font.
    const look = await csv.evaluate((el) => {
      const s = getComputedStyle(el);
      return { bg: s.backgroundColor, font: s.fontFamily, body: getComputedStyle(document.body).fontFamily };
    });
    expect(look.bg).toBe("rgba(0, 0, 0, 0)");
    expect(look.font).toBe(look.body);

    const long = "/very/long/" + "folder-name/".repeat(20) + "blast-radius.csv";
    await call(page, `api.exportList = async () => ({ path: "${long}", bytes: 1, rows: 1 });`);
    await csv.click();
    const status = panel.getByTestId("export-status");
    await expect(status).toContainText("Saved 1 row to /very/long/");
    expect(await status.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    expect(await panel.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);

    await call(page, `api.exportList = async () => { throw new Error("no"); };`);
    await panel.getByRole("button", { name: "Export JSON" }).click();
    const alert = panel.getByRole("alert");
    await expect(alert).toHaveText("The list could not be saved.");
    const border = await alert.evaluate((el) => getComputedStyle(el).borderLeftColor);
    const used = await alert.evaluate((el) => getComputedStyle(el).color);
    expect(border).toBe(used);
    await expect(panel.getByRole("button", { name: "Export JSON" })).toBeFocused();
  });
}
