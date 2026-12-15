// Editing in the Code tab (#144) in Chromium against the mock backend, under
// the shell's content security policy: typing, several cursors, search and
// replace, Ctrl+S, the unsaved dot, the close prompts, a change on disk and
// the compare view (two more editors, styled through the nonce).
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const MAIN = "0000000000000001";
const LIB = "0000000000000002";

function run<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    const mock = await window.__atlasMock();
    ${body}
  })()`) as Promise<T>;
}

async function openMain(page: Page, open: (s?: string) => Promise<void>) {
  await open("inspector");
  await run(page, `await api.select(${JSON.stringify(MAIN)});`);
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Code" }).click();
  const content = inspector.locator(".code-editor .cm-content");
  await expect(content).toContainText("src/main.rs");
  return { inspector, content };
}

const mod = process.platform === "darwin" ? "Meta" : "Control";

test("type, undo, several cursors, search and replace, save with the keyboard", async ({ page, open, shot }) => {
  const { inspector, content } = await openMain(page, open);
  const dot = inspector.getByRole("img", { name: "unsaved" });
  await content.click();
  await page.keyboard.press(`${mod}+Home`);
  await page.keyboard.type("// hi ");
  await expect(dot).toBeVisible();
  await expect.poll(() => run(page, "return (await api.getSnapshot()).unsaved;")).toEqual([MAIN]);
  await page.keyboard.press(`${mod}+z`);
  await expect(dot).toBeHidden();
  // Two cursors (Ctrl+click, Cmd+click on macOS, adds one) type at both places.
  const lines = inspector.locator(".code-editor .cm-line");
  await lines.nth(1).click();
  await page.keyboard.press("End");
  await lines.nth(3).click({ modifiers: [mod] });
  await page.keyboard.press("End");
  await page.keyboard.type(" X");
  await expect(lines.nth(1)).toHaveText("    // line 2 X");
  await expect(lines.nth(3)).toHaveText("    // line 4 X");
  // Search and replace from the keyboard.
  await page.keyboard.press(`${mod}+f`);
  const panel = inspector.locator(".cm-search");
  await expect(panel).toBeVisible();
  await panel.locator("input[name=search]").fill("line 4 X");
  await panel.locator("input[name=replace]").fill("line four");
  await panel.getByRole("button", { name: "replace all" }).click();
  await expect(lines.nth(3)).toHaveText("    // line four");
  await shot("code-edit-unsaved");
  await content.click();
  await page.keyboard.press(`${mod}+s`);
  await expect(inspector.getByTestId("code-note")).toHaveText("Saved.");
  await expect(dot).toBeHidden();
  const disk = await run<string>(page, `return (await api.readFile(${JSON.stringify(MAIN)})).text;`);
  expect(disk).toContain("    // line 2 X\n");
  expect(disk).toContain("    // line four\n");
  await expect.poll(() => run(page, "return (await api.getSnapshot()).unsaved;")).toEqual([]);
});

test("closing an unsaved tab and the window asks first", async ({ page, open, shot }) => {
  const { inspector, content } = await openMain(page, open);
  await content.click();
  await page.keyboard.press(`${mod}+Home`);
  await page.keyboard.type("x");
  await inspector.getByRole("button", { name: "Close main.rs" }).click();
  const dialog = page.getByRole("alertdialog");
  await expect(dialog).toContainText("Save changes to main.rs?");
  await shot("code-close-tab-prompt");
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(inspector.getByRole("button", { name: "main.rs", exact: false }).first()).toBeVisible();
  // The window.
  const closed = await run<boolean>(page, "return mock.simulateCloseRequest();");
  expect(closed).toBe(false);
  await expect(dialog).toContainText("Save changes before closing Atlas?");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await run<number>(page, "return mock.closedCount();")).toBe(0);
  await run(page, "mock.simulateCloseRequest();");
  await dialog.getByRole("button", { name: "Save all" }).click();
  await expect.poll(() => run<number>(page, "return mock.closedCount();")).toBe(1);
  const disk = await run<string>(page, `return (await api.readFile(${JSON.stringify(MAIN)})).text;`);
  expect(disk.startsWith("x")).toBe(true);
});

test("a change on disk: a clean tab reloads; an unsaved one offers reload, keep mine and compare", async ({ page, open, shot }) => {
  const { inspector, content } = await openMain(page, open);
  await run(page, `mock.simulateDiskChange(${JSON.stringify(MAIN)}, "changed elsewhere\\n");`);
  await expect(content).toHaveText("changed elsewhere");
  await expect(inspector.getByTestId("code-note")).toHaveText("The file changed on disk and was reloaded.");
  await content.click();
  await page.keyboard.press(`${mod}+End`);
  await page.keyboard.type("mine");
  await run(page, `mock.simulateDiskChange(${JSON.stringify(MAIN)}, "theirs\\n");`);
  const bar = inspector.getByTestId("code-conflict");
  await expect(bar).toContainText("changed on disk");
  await bar.getByRole("button", { name: "Compare" }).click();
  const compare = inspector.getByTestId("code-compare");
  await expect(compare.locator(".cm-editor")).toHaveCount(2);
  await expect(compare.locator(".cm-changedText").first()).toBeVisible();
  await shot("code-compare");
  await bar.getByRole("button", { name: "Keep mine" }).click();
  await expect(compare).toBeHidden();
  await inspector.getByRole("button", { name: "Save", exact: true }).click();
  await expect(inspector.getByTestId("code-note")).toHaveText("Saved.");
  const disk = await run<string>(page, `return (await api.readFile(${JSON.stringify(MAIN)})).text;`);
  expect(disk).toBe("changed elsewhere\nmine");
  // Another file is untouched by all this.
  const lib = await run<string>(page, `return (await api.readFile(${JSON.stringify(LIB)})).text;`);
  expect(lib).toContain("lib.rs");
});

test("the find panel's focus ring keeps clear of the checkbox label (#539)", async ({ page, open }) => {
  const { inspector, content } = await openMain(page, open);
  await content.click();
  await page.keyboard.press(`${mod}+f`);
  const panel = inspector.locator(".cm-search");
  await expect(panel).toBeVisible();
  for (const name of ["case", "re", "word"]) {
    const box = panel.locator(`input[name=${name}]`);
    await box.focus();
    const gap = await box.evaluate((el) => {
      const s = getComputedStyle(el);
      const ring = parseFloat(s.outlineOffset) + parseFloat(s.outlineWidth);
      const text = el.nextSibling as Text;
      const r = document.createRange();
      r.setStart(text, text.data.length - text.data.trimStart().length);
      r.setEnd(text, text.data.length - text.data.trimStart().length + 1);
      const left = r.getBoundingClientRect().left;
      return left - el.getBoundingClientRect().right - ring;
    });
    expect(gap, name).toBeGreaterThanOrEqual(3);
  }
});
