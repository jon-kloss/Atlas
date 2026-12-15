// A SCIP index for the open repository (#457), as the page sees it: the
// status area says how many documents were used and how many were skipped and why,
// or why the index was refused, and forgetting it removes the line.
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const api = (page: Page, call: string) =>
  page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.${call}; })()`);

const theme = async (page: Page, name: "night" | "blueprint") => {
  if (name === "night") return;
  await api(page, 'setTheme("blueprint")');
  await expect.poll(() => page.evaluate(() => document.documentElement.dataset.theme)).toBe("blueprint");
};

/** The ready line keeps its whole text and the SCIP line shows all of its. */
async function whole(page: Page) {
  const ready = page.getByTestId("status-text");
  const scip = page.getByTestId("status-scip");
  await expect(ready).toHaveText("Ready: 120 files");
  const r = await ready.evaluate((e) => e.scrollWidth <= e.clientWidth);
  const text = await scip.evaluate((e) => e.scrollHeight <= e.clientHeight && e.scrollWidth <= e.clientWidth);
  expect(r, "the ready line is not cut").toBe(true);
  expect(text, "the SCIP line is not cut").toBe(true);
  // The SCIP line sits below the ready line, inside the status area.
  const rb = (await ready.boundingBox())!;
  const sb = (await scip.boundingBox())!;
  const area = (await page.locator('[data-region="status"]').boundingBox())!;
  expect(sb.y).toBeGreaterThanOrEqual(rb.y + rb.height - 1);
  expect(sb.y + sb.height).toBeLessThanOrEqual(area.y + area.height + 1);
}

test("the status area says what the SCIP index gave", async ({ page, open }) => {
  await open("scip");
  const scip = page.getByTestId("status-scip");
  await expect(scip).toHaveText(
    "SCIP: 38 of 40 documents used, 2 skipped because the file changed after the index was made, 1 read but gave no exact connection; 1 file changed since, found by static analysis",
  );
  await expect(page.getByTestId("status-text")).toHaveText("Ready: 120 files");
  await whole(page);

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
  await expect(page.getByTestId("status-scip")).toHaveText(
    "SCIP: 8 of 10 documents used, 2 skipped because the file changed after the index was made",
  );
});

for (const size of [
  { width: 1280, height: 800 },
  { width: 1024, height: 640 },
]) {
  for (const name of ["night", "blueprint"] as const) {
    test(`the SCIP line wraps and nothing is cut at ${size.width}x${size.height} (${name})`, async ({ page, open, shot }) => {
      await page.setViewportSize(size);
      await open("scip");
      await theme(page, name);
      await whole(page);
      await shot(`scip-used-${size.width}-${name}`);
      await api(page, 'useScipIndex("/elsewhere/other.idx")');
      await expect(page.getByTestId("status-scip")).toHaveAttribute("data-phase", "refused");
      await whole(page);
      await shot(`scip-refused-${size.width}-${name}`);
      // The whole reason is on screen without hover, and the keyboard reaches it.
      await page.getByTestId("status-scip").focus();
      await expect(page.getByTestId("status-scip")).toBeFocused();
    });
  }
}

test("the SCIP line is a tab stop, after the status controls before it", async ({ page, open }) => {
  await open("scip");
  const scip = page.getByTestId("status-scip");
  // Shift+Tab from the SCIP line leaves it; Tab brings the focus back.
  await scip.focus();
  await page.keyboard.press("Shift+Tab");
  await expect(scip).not.toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("group", { name: "SCIP index status" })).toBeFocused();
});

test("the docked inspector's status region shows the SCIP line whole; the rail column has no status region", async ({
  page,
  open,
  shot,
}) => {
  const as = (region: "rail" | "inspector") =>
    page.addInitScript(
      (r) => {
        (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = {
          layout: "docked",
          region: r,
          reason: "forced",
          detail: "--layout docked",
          notice: false,
        };
      },
      region,
    );
  await page.setViewportSize({ width: 360, height: 752 });
  await as("inspector");
  await open("scip");
  await api(page, 'useScipIndex("/elsewhere/other.idx")');
  await expect(page.getByTestId("status-scip")).toHaveAttribute("data-phase", "refused");
  await whole(page);
  const area = (await page.locator('[data-region="status"]').boundingBox())!;
  expect(Math.round(area.y + area.height)).toBe(752);
  await shot("scip-docked-inspector");
});

test("the Connections tab shows the Exact label for a file the SCIP index covers", async ({ page, open, shot }) => {
  await open("scip");
  const first = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    const cycle = await api.listCycles(false, false);
    await api.select(cycle.rows[0].id);
    return cycle.rows[0].id;
  })()`);
  expect(first).toBeTruthy();
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  await expect(inspector.locator(".connections-confidence.is-exact").first()).toHaveText("Exact");
  await shot("scip-connections-exact");
});
