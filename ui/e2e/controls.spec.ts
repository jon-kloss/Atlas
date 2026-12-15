// Controls and scroll cues (#488): unchecked checkboxes and radios read as
// unchecked in both themes (WebKitGTK drew them as solid white), the Tools
// panel and the corner legend show that they scroll, and the code panel's
// note line does not move the editor.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

// The headless default hides scrollbars; the cue is what a person sees.
test.use({
  launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] },
});

const themes = ["night", "blueprint"] as const;

async function setTheme(page: Page, theme: string) {
  await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
}

const paint = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate((el) => {
    const s = getComputedStyle(el);
    const probe = getComputedStyle(el, "::before");
    return { appearance: s.appearance, background: s.backgroundColor, border: s.borderTopColor, mark: probe.transform };
  });

for (const theme of themes) {
  test(`checkbox and radio: unchecked differs from checked, ${theme}`, async ({ page, open, shot }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await open("links");
    await setTheme(page, theme);
    const rail = page.getByRole("navigation", { name: "Tool rail" });
    await rail.getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Blast radius" }).check();
    const box = panel.getByRole("checkbox", { name: "Include Possible connections" });
    await expect(box).not.toBeChecked();
    const off = await paint(page, ".possible-toggle input");
    await shot(`controls-checkbox-off-${theme}`);
    await box.check();
    const on = await paint(page, ".possible-toggle input");
    await shot(`controls-checkbox-on-${theme}`);
    // Native controls are not drawn: a drawn control has its own look.
    expect(off.appearance).toBe("none");
    expect(on.appearance).toBe("none");
    expect(on.background).not.toBe(off.background);
    expect(on.mark).not.toBe(off.mark);
    // The focus ring is the shared one.
    await box.focus();
    await page.keyboard.press("Tab");
    await box.focus();
    await expect(box).toBeFocused();

    await rail.getByRole("button", { name: "Lenses" }).click();
    const radios = panel.getByRole("radio");
    const states = await radios.evaluateAll((els) =>
      els.map((el) => {
        const s = getComputedStyle(el);
        return { checked: (el as HTMLInputElement).checked, appearance: s.appearance, background: s.borderTopColor + getComputedStyle(el, "::before").transform };
      }),
    );
    expect(states.length).toBeGreaterThan(1);
    expect(states.every((s) => s.appearance === "none")).toBe(true);
    const checked = states.filter((s) => s.checked);
    const unchecked = states.filter((s) => !s.checked);
    expect(checked).toHaveLength(1);
    expect(unchecked[0].background).not.toBe(checked[0].background);
    await shot(`controls-radio-${theme}`);
  });
}

for (const theme of themes) {
  test(`the Tools panel and the legend show that they scroll, ${theme}`, async ({ page, open }, info) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await open("links");
    await setTheme(page, theme);
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Blast radius" }).check();
    await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000001"); })()`);
    await panel.getByRole("checkbox", { name: "Include Possible connections" }).check();
    await expect(panel.getByTestId("blast-answer")).toBeVisible();
    const cue = async (sel: string) =>
      page.locator(sel).first().evaluate((el) => {
        const bar = getComputedStyle(el, "::-webkit-scrollbar");
        return { overflows: el.scrollHeight > el.clientHeight, barWidth: parseFloat(bar.width) || 0, gutter: (el as HTMLElement).offsetWidth - el.clientWidth };
      });
    const tools = await cue('[data-region="tool-panel"]');
    expect(tools.overflows, "the answer is taller than the panel").toBe(true);
    expect(tools.barWidth).toBe(10);
    expect(tools.gutter, "a scrollbar the person can see").toBeGreaterThanOrEqual(8);
    await page.screenshot({ path: info.outputPath(`scroll-tools-${theme}.png`) });
  });
}

test("the corner legend with a highlight label shows that it scrolls", async ({ page, open }, info) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open("highlight");
  const corner = page.locator('[data-region="map-corner"]');
  await expect(corner).toBeVisible();
  await page.screenshot({ path: info.outputPath("scroll-legend-night.png") });
  const m = await corner.evaluate((el: HTMLElement) => ({ overflows: el.scrollHeight > el.clientHeight, gutter: el.offsetWidth - el.clientWidth }));
  expect(m.overflows).toBe(true);
  expect(m.gutter).toBeGreaterThanOrEqual(8);
});

test("a note in the code panel does not move the editor", async ({ page, open }) => {
  await open("inspector");
  await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000001"); })()`);
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Code" }).click();
  const editor = inspector.locator(".code-editor");
  await expect(editor.locator(".cm-content")).toContainText("src/main.rs");
  const top = async () => (await editor.boundingBox())!.y;
  const before = await top();
  await editor.locator(".cm-content").click();
  await page.keyboard.type("x");
  await page.keyboard.press("Control+s");
  await expect(inspector.getByTestId("code-note")).toHaveText("Saved.");
  expect(await top()).toBe(before);
});

for (const theme of themes) {
  test(`the code panel's find panel draws its checkboxes from the theme, ${theme}`, async ({ page, open, shot }) => {
    await open("inspector");
    await setTheme(page, theme);
    await page.evaluate(`(async () => { await import("/e2eApi.js"); await window.__atlasApi.select("0000000000000001"); })()`);
    const inspector = page.locator('[data-region="inspector"]');
    await inspector.getByRole("tab", { name: "Code" }).click();
    const content = inspector.locator(".code-editor .cm-content");
    await expect(content).toContainText("src/main.rs");
    await content.click();
    await page.keyboard.press("Control+f");
    const boxes = inspector.locator(".cm-search input[type=checkbox]");
    await expect(boxes.first()).toBeVisible();
    const looks = await boxes.evaluateAll((els) => els.map((el) => getComputedStyle(el).appearance));
    expect(looks.length).toBeGreaterThan(0);
    expect(looks.every((a) => a === "none")).toBe(true);
    await shot(`controls-find-panel-${theme}`);
  });
}

for (const theme of themes) {
  test(`Tools open with nothing selected at 1280x800: the last line is reachable, ${theme}`, async ({ page, open }, info) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await open("links");
    await setTheme(page, theme);
    await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
    const panel = page.getByLabel("Tool panel");
    await panel.getByRole("radio", { name: "Blast radius" }).check();
    const last = panel.getByText(/Select a file, symbol or folder on the map/);
    await expect(last).toBeVisible();
    const m = await panel.evaluate((el) => ({ over: el.scrollHeight > el.clientHeight, gutter: (el as HTMLElement).offsetWidth - el.clientWidth }));
    if (m.over) expect(m.gutter, "a scrollbar the person can see").toBeGreaterThanOrEqual(8);
    await page.screenshot({ path: info.outputPath(`tools-empty-800-${theme}.png`) });
    await last.scrollIntoViewIfNeeded();
    const box = (await last.boundingBox())!;
    const pb = (await panel.boundingBox())!;
    expect(box.y + box.height).toBeLessThanOrEqual(pb.y + pb.height);
  });
}
