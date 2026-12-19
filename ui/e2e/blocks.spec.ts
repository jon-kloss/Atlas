import { test, expect } from "./fixtures";

test("Debug exports the indexed parse problems through the list save command", async ({ page }) => {
  await page.goto("/?mock=problems&blocks");
  await page.getByRole("button", { name: "Debug", exact: true }).click();
  await page.getByRole("button", { name: "5 parse problems" }).click();
  const pane = page.locator(".bw-pane");
  await expect(pane.getByTestId("problems-list").getByRole("listitem")).toHaveCount(5);
  for (const format of ["CSV", "JSON"]) {
    await pane.getByRole("button", { name: `Export ${format}` }).click();
    await expect(pane.getByTestId("export-status")).toHaveText(`Saved 5 rows to /mock/exports/parse-problems.${format.toLowerCase()}.`);
  }
});

test("the idle map keeps file labels stable through a pointer press", async ({ page, shot }) => {
  await page.goto("/?mock=small&blocks");
  const label = page.locator(".block-labels").getByRole("button", { name: "main.rs", exact: true });
  await expect(label).toBeVisible();
  await shot("blocks-file-labels");
  await label.click({ delay: 100 });
  await expect(page.locator(".bw-pane")).toContainText("src/main.rs");
  await page.getByRole("button", { name: "Ask", exact: true }).click();
  await page.getByRole("button", { name: "Explain this file" }).click();
  await expect(page.locator(".bw-ask [role=status]")).toContainText("src/main.rs");
  await page.getByRole("button", { name: "Debug", exact: true }).click();
  await page.getByLabel("Pasted evidence").fill("at run (src/main.rs:2:4)");
  await page.getByRole("button", { name: "Locate files" }).click();
  await expect(page.locator(".bw-row")).toContainText("src/main.rs · L2");
});

test("block map connects visible files, the inspector, local questions and a paused flow", async ({ page, shot }) => {
  await page.goto("/?mock=search&blocks");
  const pane = page.locator(".bw-pane");
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  await expect(pane).toHaveCount(0);
  await expect(page.locator(".bw footer")).toContainText("3,365 files");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toBeVisible();
  const ask = page.getByRole("textbox", { name: "Ask Atlas" });
  await expect(ask).toHaveCount(0);
  await expect(button("Ask")).toBeInViewport();
  await shot("blocks-repository");
  await page.keyboard.press("Control+f");
  await page.getByLabel("Filter file paths").fill("crates/cli/tests/args_binary.rs");
  await pane.locator(".bw-row").first().click();
  await expect(pane).toContainText("args_binary.rs");
  await expect(pane.getByRole("tab", { name: "History" })).toBeVisible();
  await button("Notes").click();
  await page.getByLabel("Note", { exact: true }).fill("Check the arguments");
  await button("Pin note").click();
  await expect(pane).toContainText("Check the arguments");
  await button("Ask").click();
  await ask.fill("Largest files");
  await ask.press("Enter");
  await expect(pane.locator(".bw-ask .bw-row")).toHaveCount(10);
  await expect(pane).toHaveAttribute("aria-label", "Ask Atlas");
  await button("Flows").click();
  await pane.getByLabel("From", { exact: true }).fill("Cargo.toml");
  await pane.getByLabel("To", { exact: true }).fill(".github/workflows/ci.yml");
  await button("Trace path").click();
  await expect(pane.locator(".bw-row")).toHaveCount(3);
  await pane.locator(".bw-row").nth(1).click();
  await expect(button("Resume")).toBeVisible();
  await button("Close panel").click();
  await expect(pane).toHaveCount(0);
  await button("Flows").click();
  await expect(button("Resume")).toBeVisible();
  await pane.getByLabel("From", { exact: true }).fill(".github/workflows/ci.yml");
  await pane.getByLabel("To", { exact: true }).fill("Cargo.toml");
  await button("Trace path").click();
  // A likely call closes the fixture's cycle, so even the long return trip is forward.
  await expect(pane).toContainText("Shortest path · From → To · 3363 stops");
  await expect(pane.locator(".bw-row")).toHaveCount(8);
  await pane.getByRole("button", { name: "Export JSON" }).click();
  await expect(pane.getByTestId("export-status")).toHaveText("Saved 3,363 rows to /mock/exports/path.json.");
  await button("Next stops").click();
  await expect(pane.locator(".bw-row").first()).toHaveText(/^9\s/);
  await button("Previous stops").click();
  await expect(pane.locator(".bw-row").first()).toContainText(".github/workflows/ci.yml");
  await button("2D").click();
  await expect(button("3D")).toBeVisible();
  await button("Lenses").click();
  await expect(page.locator("#tool-panel-lenses")).toBeVisible();
  await button("Tools").click();
  await expect(page.locator(".region-tool-panel")).toBeVisible();
});

test("keyboard navigation opens a file without shrinking the map at minimum width", async ({ page, shot }) => {
  await page.setViewportSize({ width: 1024, height: 640 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=small&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
  const width = (await canvas.boundingBox())!.width;
  await canvas.focus();
  await page.keyboard.press("Tab");
  await expect(canvas).toHaveAttribute("data-focused", /^[0-9a-f]{16}$/);
  const first = await canvas.getAttribute("data-focused");
  await page.keyboard.press("ArrowRight");
  if (first === await canvas.getAttribute("data-focused")) await page.keyboard.press("ArrowLeft");
  await expect(canvas).not.toHaveAttribute("data-focused", first!);
  await page.keyboard.press("Enter");
  await expect(page.locator(".bw-pane")).toBeVisible();
  await expect(page.getByRole("button", { name: "Close panel" })).toBeFocused();
  expect((await canvas.boundingBox())!.width).toBe(width);
  await shot("blocks-narrow-inspector");
  await page.keyboard.press("Escape");
  await expect(canvas).toBeFocused();
  await page.keyboard.press("2");
  await expect(page.getByRole("button", { name: "3D", exact: true })).toBeVisible();
});

test("search previews restore the camera and a committed file lights both directions", async ({ page, shot }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=search&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
  const position = () => canvas.evaluate(({ dataset: d }) => [d.x, d.z, d.zoom]);
  const home = await position();
  const search = page.getByRole("combobox", { name: /Search files/ });
  const results = page.getByRole("listbox", { name: "Search results" });
  for (const commit of [false, true]) {
    await page.keyboard.press("Control+k");
    await search.fill("args_binary");
    await expect(results).toContainText("args_binary.rs");
    await search.press("ArrowDown");
    await expect(canvas).toHaveAttribute("data-preview", /^[0-9a-f]{16}$/);
    await expect.poll(position).not.toEqual(home);
    expect(Number(await canvas.getAttribute("data-labels"))).toBeLessThanOrEqual(60);
    expect(Number(await canvas.getAttribute("data-buildings"))).toBeLessThanOrEqual(4000);
    await search.press(commit ? "Enter" : "Escape");
    await expect(canvas).toHaveAttribute("data-preview", "");
    if (!commit) await expect.poll(position).toEqual(home);
  }
  await expect(canvas).toHaveAttribute("data-incoming", /^[1-9]/);
  await expect(canvas).toHaveAttribute("data-outgoing", /^[1-9]/);
  const selected = await position();
  await canvas.focus();
  await page.keyboard.press("d");
  await expect.poll(position).not.toEqual(selected);
  await page.keyboard.press("Control+k");
  await search.fill("args_binary");
  await expect(results).toContainText("args_binary.rs");
  await search.press("Enter");
  await expect.poll(position).toEqual(selected);
  await page.getByLabel("Map legend").click();
  await expect(page.getByLabel("Include possible connections")).toBeVisible();
  const stage = page.locator(".bw-stage");
  async function expectClearLabels() {
    await expect(stage.locator(".bw-legend > details")).toHaveAttribute("open", "");
    // Let ResizeObserver measure the new controls and the scene draw its next
    // frame. Read all rectangles together: a redraw replaces every label.
    await expect.poll(() => stage.evaluate(async (map) => {
      await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
      const bounds = map.getBoundingClientRect();
      const controls = Array.from(map.querySelectorAll(".bw-dock, .bw-view, .bw-legend"))
        .map((el) => ({ name: el.className, rect: el.getBoundingClientRect() }))
        .filter(({ rect }) => rect.width > 0 && rect.height > 0);
      const overlaps: string[] = [];
      let visible = 0;
      for (const label of Array.from(map.querySelectorAll(".block-labels button"))) {
        const r = label.getBoundingClientRect();
        if (!r.width || !r.height || !label.textContent || getComputedStyle(label).visibility !== "visible" ||
          r.right <= bounds.left || r.left >= bounds.right || r.bottom <= bounds.top || r.top >= bounds.bottom) continue;
        visible++;
        for (const { name, rect } of controls) {
          if (r.left < rect.right && r.right > rect.left && r.top < rect.bottom && r.bottom > rect.top)
            overlaps.push(label.textContent + " under " + name);
        }
      }
      return { controls: controls.length, hasLabels: visible > 0, overlaps };
    })).toEqual({ controls: 3, hasLabels: true, overlaps: [] });
  }
  await expectClearLabels();
  await shot("blocks-connections");

  await page.getByRole("button", { name: "Ask", exact: true }).click();
  await page.setViewportSize({ width: 800, height: 600 });
  await expect(page.getByRole("complementary", { name: "Ask Atlas" })).toBeVisible();
  await expect.poll(() => stage.evaluate((el) => el.clientWidth)).toBeLessThan(610);
  await expectClearLabels();
});

test("two Enter presses zoom through the narrow inspector and Outline sorts the current files", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 640 });
  await page.goto("/?mock=small&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-zoom", "1");
  await canvas.focus();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(canvas).not.toHaveAttribute("data-zoom", "1");
  await page.getByRole("button", { name: "Outline", exact: true }).click();
  const table = page.getByRole("table");
  await table.getByRole("button", { name: "Lines" }).click();
  await expect(table.getByRole("columnheader", { name: /Lines/ })).toHaveAttribute("aria-sort", "descending");
  await page.getByLabel("Filter file paths").fill("main.rs");
  await expect(table.getByRole("rowheader")).toHaveCount(1);
  await table.getByRole("button", { name: /main.rs/ }).click();
  await expect(page.locator(".bw-pane")).toContainText("src/main.rs");
});
