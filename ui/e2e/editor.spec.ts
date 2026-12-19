// Open in editor (#146) in the browser against the mock backend: the
// inspector button, Ctrl+Enter, and the one failure message. The real
// launch is Rust's and is covered by its tests; nothing here starts an
// editor.
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const id = (n: number) => n.toString(16).padStart(16, "0");

async function select(page: Page, node: string) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.select(${JSON.stringify(node)});
  })()`);
}

const calls = (page: Page) =>
  page.evaluate(() => (globalThis as { __atlasEditorCalls?: unknown[] }).__atlasEditorCalls ?? []);

test("the button and Ctrl+Enter open the selected file; plain Enter does not", async ({ page, open, shot }) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  const button = inspector.getByRole("button", { name: "Open in editor" });
  await expect(button).toBeEnabled();
  await button.click();
  await expect.poll(() => calls(page)).toEqual([{ node: id(1), line: null, column: null }]);
  await shot("open-in-editor-button");

  // The button had the focus, and Enter on a button clicks it: leave it.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("Enter");
  await page.keyboard.press("Control+Enter");
  await expect.poll(async () => (await calls(page)).length).toBe(2);
});

test("a failed launch says so in the status area, and can be dismissed", async ({ page, open, shot }) => {
  await open("inspector");
  await select(page, id(1));
  await page.evaluate(() => {
    (globalThis as { __atlasEditorFails?: boolean }).__atlasEditorFails = true;
  });
  await page.keyboard.press("Control+Enter");
  const notice = page.locator('[data-notice="editor"]');
  await expect(notice).toContainText("Could not open VS Code. Is it installed?");
  await shot("open-in-editor-failed");
  await notice.getByRole("button", { name: "Dismiss" }).click();
  await expect(notice).toHaveCount(0);
});

test("a custom template keeps its argument order across edits", async ({ page, open }) => {
  await open("inspector");
  await select(page, id(1));
  const choose = page.getByRole("button", { name: "Choose default editor" });
  await choose.click();
  const dialog = page.getByRole("dialog", { name: "Choose default editor" });
  await dialog.getByRole("combobox").selectOption("browse");
  const args = "--line\n{line}\n--column\n{column}\n{path}";
  await dialog.getByRole("textbox").fill(args);
  await dialog.getByRole("button", { name: "Browse and save" }).click();
  await expect(choose).toHaveText("Editor · Local editor");
  await choose.click();
  await expect(dialog.getByRole("textbox")).toHaveValue(args);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect.poll(() => calls(page)).toEqual([]);
});

test("a suggestion is optional and the saved target can change", async ({ page, open, shot }) => {
  await open("inspector");
  await select(page, id(1));
  const choose = page.getByRole("button", { name: "Choose default editor" });
  await expect(choose).toHaveText("Suggested · Zed");
  await choose.click();
  const dialog = page.getByRole("dialog", { name: "Choose default editor" });
  const editor = dialog.getByRole("combobox");
  await expect(editor).toHaveValue("zed");
  await expect(editor.locator("option")).toHaveText(["Zed", "VS Code", "Choose an executable…"]);
  await shot("editor-suggestion");
  await dialog.getByRole("button", { name: "Save default" }).click();
  await expect(choose).toHaveText("Editor · Zed");
  await page.getByTestId("open-in-editor").click();
  await choose.click();
  await editor.selectOption("vscode");
  await dialog.getByRole("button", { name: "Save default" }).click();
  await expect(choose).toHaveText("Editor · VS Code");
  await page.keyboard.press("Control+Enter");
  await expect.poll(() => calls(page)).toEqual([
    { editor: "zed", node: id(1), line: null, column: null },
    { editor: "vscode", node: id(1), line: null, column: null },
  ]);
});
