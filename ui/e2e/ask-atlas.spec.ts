import { expect, test } from "./fixtures";

test("Ask opens on the left rail, visits a file and leaves the map and global search usable", async ({ page, shot }) => {
  await page.setViewportSize({ width: 1024, height: 640 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=search&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
  const rail = page.getByRole("navigation", { name: "Workspace" });
  const trigger = rail.getByRole("button", { name: "Ask", exact: true });
  const panel = page.getByRole("complementary", { name: "Ask Atlas", exact: true });
  const input = panel.getByRole("textbox");
  const caretAtEnd = () => input.evaluate((el: HTMLTextAreaElement) =>
    el.selectionStart === el.value.length && el.selectionEnd === el.value.length);
  const camera = () => canvas.evaluate(({ dataset: d }) => [d.x, d.z, d.zoom]);
  const home = await camera();
  await expect(trigger).toHaveAttribute("aria-pressed", "false");
  await expect(trigger).toHaveAttribute("title", /Ask in the search bar/);
  await expect(trigger).toHaveAttribute("aria-keyshortcuts", "Control+Shift+K Meta+Shift+K");
  await expect(rail.getByRole("button").nth(1)).toHaveText("Ask");
  await expect(input).toHaveCount(0);
  await shot("ask-rail-collapsed");
  const legend = page.getByLabel("Map legend");
  await legend.click();
  await trigger.focus();
  await trigger.press("Enter");
  await expect(input).toBeFocused();
  await expect(panel).toContainText("Local index");
  await expect(trigger).toHaveAttribute("aria-pressed", "true");
  await expect(legend).toBeVisible();
  await expect(panel).toBeInViewport({ ratio: 1 });
  const mapBesideAsk = async () => {
    const bounds = (await panel.boundingBox())!;
    const map = (await canvas.boundingBox())!;
    return bounds.x + bounds.width <= map.x + 1 && map.width > 400;
  };
  await expect.poll(mapBesideAsk).toBe(true);
  await shot("ask-rail-expanded");
  await input.fill("Where is crates/cli/tests/args_binary.rs?");
  await input.press("Enter");
  const file = "crates/cli/tests/args_binary.rs";
  await expect(panel.locator(".bw-ask-context")).toContainText(file);
  await expect(panel.getByRole("status")).toContainText("Checked file paths");
  await expect(panel.getByRole("status")).toContainText("1 matching file path for");
  await expect(input).toBeFocused();
  expect(await caretAtEnd()).toBe(true);
  await expect.poll(camera).not.toEqual(home);
  await expect(page.locator(".bw-pane")).toHaveCount(1);
  await shot("ask-rail-navigated");

  await page.setViewportSize({ width: 800, height: 600 });
  const dock = (await page.locator(".bw-dock").boundingBox())!;
  const view = (await page.locator(".bw-view").boundingBox())!;
  await expect.poll(mapBesideAsk).toBe(true);
  const narrowMap = (await canvas.boundingBox())!;
  const centerY = narrowMap.y + narrowMap.height / 2;
  expect(dock.y + dock.height).toBeLessThanOrEqual(view.y);
  expect(view.x + view.width).toBeLessThanOrEqual(narrowMap.x + narrowMap.width);
  expect(view.y + view.height).toBeLessThan(centerY);
  const legendBounds = (await page.locator(".bw-legend").boundingBox())!;
  expect(legendBounds.y).toBeGreaterThan(centerY);
  await expect(legend).toBeInViewport();
  await expect(page.locator(".bw-legend > details")).toHaveAttribute("open", "");
  await expect.poll(camera).not.toEqual(home);
  await expect(panel.locator(".bw-row").first()).toBeInViewport({ ratio: 1 });
  await expect(panel.locator(".bw-row").first()).toContainText(file);
  await expect(panel.locator(".bw-ask-context b")).toHaveText("args_binary.rs");
  expect(await input.evaluate((el) => el.scrollHeight <= el.clientHeight + 1)).toBe(true);
  await shot("ask-rail-narrow-result");

  const context = panel.locator(".bw-ask-context");
  const back = panel.getByRole("button", { name: "Back to previous view" });
  await back.focus();
  await page.keyboard.press("Enter");
  await expect(input).toBeFocused();
  await expect(context).toHaveText("Repository");
  await expect.poll(camera).toEqual(home);
  await input.press("Enter");
  await expect(context).toContainText(file);
  await expect.poll(camera).not.toEqual(home);
  const selected = await camera();
  await input.fill("Show me .github/workflows/ci.yml");
  await input.press("Enter");
  await expect(context).toContainText(".github/workflows/ci.yml");
  await panel.getByRole("button", { name: "Back to previous file" }).press("Enter");
  await expect(input).toBeFocused();
  await expect(context).toContainText(file);
  await expect.poll(camera).toEqual(selected);
  await input.fill("Where is args_binary.rs?");
  await input.press("Enter");
  await expect(panel.getByRole("status")).toContainText("matching file paths");
  await expect(panel.locator(".bw-row").nth(1)).toBeAttached();
  expect(await camera()).toEqual(selected);

  await input.press("Escape");
  await expect(panel).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await expect(legend).toBeVisible();
  await page.keyboard.press("Control+k");
  const search = page.getByRole("combobox", { name: /Search files/ });
  await expect(search).toBeFocused();
  await search.press("Escape");

  await page.getByRole("button", { name: "Light", exact: true }).click();
  await expect(page.getByRole("button", { name: "Dark", exact: true })).toBeVisible();
  await trigger.click();
  await expect(input).toBeFocused();
  expect(await caretAtEnd()).toBe(true);
  await expect(panel).toBeInViewport({ ratio: 1 });
  await shot("ask-rail-light-choices");
  await page.setViewportSize({ width: 1440, height: 800 });
  await expect.poll(mapBesideAsk).toBe(true);
  await shot("ask-rail-desktop-choices");
  await panel.locator(".bw-row").first().press("Enter");
  await expect(page.locator(".bw-pane")).toBeVisible();
  await expect(panel).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Close panel" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(trigger).toBeFocused();
});

for (const [width, height] of [[1024, 640], [800, 600]]) {
  test(`the legend leaves the selected WebGL roof visible and clickable at ${width}px`, async ({ page }, info) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.goto("/?mock=search&blocks");
    const canvas = page.getByLabel("Interactive file blocks");
    await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
    await page.getByRole("button", { name: "Ask", exact: true }).click();
    const input = page.getByRole("textbox", { name: "Ask Atlas" });
    await input.fill("Where is crates/cli/tests/args_binary.rs?");
    await input.press("Enter");
    await expect(page.locator(".bw-ask-context b")).toHaveText("args_binary.rs");
    await expect(canvas).not.toHaveAttribute("data-zoom", "1");
    // Expose the roof itself for the pixel and pointer checks. A floating
    // label still renders and accepts clicks over the missing pixels (#639).
    await page.getByLabel("Map labels").selectOption("Off");
    await expect(canvas).toHaveAttribute("data-labels", "0");
    const roof = async (legend: "collapsed" | "expanded") => {
      // Read Chromium's final composite, not the WebGL drawing buffer. This
      // fixture has one amber selection in a field of green blocks.
      const png = await page.screenshot({
        fullPage: true, scale: "css", path: info.outputPath(`ask-legend-${legend}-${width}.png`),
      });
      return canvas.evaluate(async (el, encoded) => {
        const bytes = Uint8Array.from(atob(encoded), (c) => c.charCodeAt(0));
        const image = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
        const map = el.getBoundingClientRect();
        const x = Math.round(map.left + map.width / 2) - 50;
        const y = Math.ceil(document.querySelector(".bw-view")!.getBoundingClientRect().bottom);
        const probe = document.createElement("canvas");
        probe.width = 100;
        probe.height = Math.floor(map.top + map.height / 2) - y;
        const ctx = probe.getContext("2d")!;
        ctx.drawImage(image, -x, -y);
        image.close();
        const pixels = ctx.getImageData(0, 0, probe.width, probe.height).data;
        let count = 0, sx = 0, sy = 0;
        for (let i = 0; i < pixels.length; i += 4) {
          const r = pixels[i], g = pixels[i + 1], b = pixels[i + 2];
          if (r > 160 && r > g * 1.1 && g > b * 1.25) {
            count++;
            sx += (i / 4) % probe.width;
            sy += Math.floor(i / 4 / probe.width);
          }
        }
        return { count, x: x + sx / Math.max(count, 1), y: y + sy / Math.max(count, 1) };
      }, png.toString("base64"));
    };
    const before = await roof("collapsed");
    expect(before.count).toBeGreaterThan(150);
    await page.getByLabel("Map legend").click();
    await expect(page.locator(".bw-legend > details")).toHaveAttribute("open", "");
    const after = await roof("expanded");
    expect(after.count).toBeGreaterThan(before.count * 0.95);
    await page.mouse.click(after.x, after.y);
    await expect(page.locator(".bw-pane .inspector-body")).toContainText("args_binary.rs");
  });
}

test("header Ask shares a draft with the rail and never feeds it into search", async ({ page, shot }) => {
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=search&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
  const trigger = page.getByRole("button", { name: "Ask", exact: true });
  const search = page.getByRole("combobox", { name: /Search files/ });
  const top = page.locator("header").getByRole("textbox", { name: "Ask Atlas" });
  const panel = page.getByRole("complementary", { name: "Ask Atlas" });
  const field = panel.getByRole("textbox", { name: "Ask Atlas" });
  const draft = "Where is crates/cli/tests/args_binary.rs?";
  await canvas.focus();
  await page.keyboard.press("Control+Shift+k");
  await expect(top).toBeFocused();
  await top.fill(draft);
  await shot("ask-header-question");
  await top.press("Escape");
  await expect(canvas).toBeFocused();
  await expect(search).toBeVisible();
  await expect(search).toHaveValue("");
  await trigger.click();
  await expect(field).toHaveValue(draft);
  await field.press("Shift+Enter");
  await expect(field).toHaveValue(draft + "\n");
  await field.press("Meta+Shift+k");
  await expect(top).toBeFocused();
  await expect(top).toHaveValue(draft + "\n");
  await expect(field).toHaveCount(0);
  await top.press("Shift+Enter");
  await top.press("x");
  await top.press("Escape");
  await trigger.click();
  await expect(field).toHaveValue(draft + "\n\nx");
  await field.fill(draft);
  await field.press("Control+Shift+k");
  await expect(top).toBeFocused();
  await top.press("Control+k");
  await expect(search).toBeFocused();
  await expect(search).toHaveValue("");
  await search.fill("args_binary");
  const results = page.getByRole("listbox", { name: "Search results" });
  await expect(results).toContainText("args_binary.rs");
  await search.press("Control+Shift+k");
  await expect(top).toBeFocused();
  await expect(top).toHaveValue(draft);
  await expect(results).toHaveCount(0);
  await top.press("Enter");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue(draft);
  await expect(search).toBeVisible();
  await expect(search).not.toHaveValue(draft);
  await expect(top).toHaveCount(0);
  await expect(panel.locator(".bw-ask-context b")).toHaveText("args_binary.rs");
  await expect(panel.getByRole("status")).toContainText("1 matching file path");
  await expect(canvas).not.toHaveAttribute("data-zoom", "1");
  await expect(page.locator(".bw-legend > details")).not.toHaveAttribute("open", "");
  await shot("ask-header-answer");
});

test("Ask grows with the draft in both locations without moving the map", async ({ page, shot }) => {
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/?mock=search&blocks");
  const canvas = page.getByLabel("Interactive file blocks");
  await expect(canvas).toHaveAttribute("data-buildings", /^[1-9]/);
  const field = page.getByRole("textbox", { name: "Ask Atlas" });
  const send = page.getByRole("button", { name: "Submit question" });
  const exit = page.getByRole("button", { name: "Exit Ask mode" });
  const height = () => field.evaluate((el) => el.clientHeight);
  const fits = () => field.evaluate((el) =>
    el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1);
  const paragraph = "Which files depend on crates/cli/tests/args_binary.rs, and which of those files " +
    "should I look at first if I need to change how binary arguments are handled?";
  const exercise = async () => {
    await field.fill("Why?");
    const initial = await height();
    await field.press("End");
    await field.press("Shift+Enter");
    await field.press("Shift+Enter");
    await field.press("x");
    await expect.poll(height).toBeGreaterThan(initial);
    await expect.poll(fits).toBe(true);
    await field.fill("");
    await page.keyboard.insertText("W".repeat(120));
    await expect.poll(height).toBeGreaterThan(initial);
    await expect.poll(fits).toBe(true);
    await field.fill("Check this path\n".repeat(100));
    await expect.poll(fits).toBe(false);
    expect(await height()).toBeLessThan(page.viewportSize()!.height / 2);
    expect(await field.evaluate((el) => el.scrollHeight > el.clientHeight &&
      getComputedStyle(el).overflowY === "auto")).toBe(true);
    await expect(send).toBeInViewport({ ratio: 1 });
    await field.fill("Why?");
    await expect.poll(height).toBe(initial);
    await field.fill(paragraph);
    await expect.poll(height).toBeGreaterThan(initial);
    await expect.poll(fits).toBe(true);
  };

  const home = await canvas.boundingBox();
  await page.keyboard.press("Control+Shift+k");
  await exercise();
  await expect(exit).toBeInViewport({ ratio: 1 });
  expect(await canvas.boundingBox()).toEqual(home);
  await shot("ask-header-expanded");
  const wide = await height();
  await page.setViewportSize({ width: 820, height: 850 });
  await expect.poll(height).toBeGreaterThan(wide);
  await expect.poll(fits).toBe(true);
  await exit.click();
  await page.getByRole("button", { name: "Ask", exact: true }).click();
  await expect(field).toHaveValue(paragraph);
  await expect.poll(fits).toBe(true);
  await shot("ask-rail-expanded-draft");
  await exercise();
  await field.press("Control+Shift+k");
  await expect(exit).toBeVisible();
  await expect(field).toHaveValue(paragraph);
  await expect.poll(height).toBeGreaterThan(wide);
  await expect.poll(fits).toBe(true);
});
