// The inspector and its Overview tab (#138) in the browser against the mock
// backend, in both themes. Selection goes through the page's API client, as
// a click on the map would; the CPU pick of #131 is not in a browser.
import { expect, test } from "./fixtures";
import type { Page } from "@playwright/test";

const id = (n: number) => n.toString(16).padStart(16, "0");

async function select(page: Page, node: string) {
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.select(${JSON.stringify(node)});
  })()`);
}

const selected = (page: Page) =>
  page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return (await window.__atlasApi.getSnapshot()).selection?.name;
  })()`);

test("a file fills the inspector: header, one tab, facts and symbols in source order", async ({
  page,
  open,
  shot,
}) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  await expect(inspector.getByTestId("inspector-name")).toHaveText("main.rs");
  await expect(inspector.getByTestId("inspector-path")).toHaveText("src/main.rs");
  await expect(inspector.getByRole("tab")).toHaveText(["Overview", "Code", "Connections", "History"]);
  await expect(inspector.getByLabel("File facts")).toContainText("Source, tower");
  await expect(inspector.getByLabel("File facts")).toContainText("4 x 4 cells");
  const names = await inspector.getByTestId("symbol-row").locator(".symbol-name").allTextContents();
  expect(names).toEqual(["Counter", "new", "bump", "Config", "load", "main"]);
  await expect(inspector).not.toContainText(/risk markers|summary/i);
  await shot("inspector-file-night");
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.setTheme("blueprint");
  })()`);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "blueprint");
  await shot("inspector-file-blueprint");
});

test("a symbol row selects and flies; the file link of a symbol selects its file", async ({ page, open }) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("button", { name: /bump, line 13/ }).click();
  await expect(inspector.getByTestId("inspector-name")).toHaveText("bump");
  await expect(inspector.getByTestId("signature")).toBeVisible();
  await expect(inspector.getByText("13 to 20")).toBeVisible();
  const loc = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return (await window.__atlasApi.getSnapshot()).location.level;
  })()`);
  expect(loc).toBe("symbols");
  await inspector.getByRole("button", { name: "Select file main.rs" }).click();
  await expect(inspector.getByTestId("inspector-name")).toHaveText("main.rs");
  expect(await selected(page)).toBe("main.rs");
});

test("a file with 5,000 symbols draws under 100 rows and scrolls", async ({ page, open }) => {
  await open("inspector");
  await select(page, id(0x50));
  const inspector = page.locator('[data-region="inspector"]');
  const list = inspector.getByTestId("symbol-list");
  await expect(list).toBeVisible();
  await expect(inspector.getByText("Symbols (5,000)")).toBeVisible();
  expect(await inspector.getByTestId("symbol-row").count()).toBeLessThan(100);
  await list.evaluate((el) => {
    el.scrollTop = 28 * 4000;
  });
  await expect(list.getByText("function_4000", { exact: true })).toBeVisible();
  expect(await inspector.getByTestId("symbol-row").count()).toBeLessThan(100);
});

test("HTML in names renders literally; an asset has no line count; badges are words", async ({
  page,
  open,
}) => {
  await open("inspector");
  const inspector = page.locator('[data-region="inspector"]');
  await select(page, id(3));
  await expect(inspector.getByTestId("inspector-name")).toHaveText("<b>not bold</b>.rs");
  await expect(inspector.getByText("<img src=x onerror=alert(1)>")).toBeVisible();
  expect(await page.locator("img").count()).toBe(0);
  await select(page, id(0x51));
  await expect(inspector.getByTestId("inspector-name")).toHaveText("logo.png");
  await expect(inspector.getByLabel("File facts")).not.toContainText("Lines of code");
  await select(page, id(0x52));
  await expect(inspector.getByLabel("Notes about this file")).toContainText("Parse problems");
  await expect(inspector.getByLabel("Notes about this file")).toContainText("Very large");
});

test("the inspector works from the keyboard", async ({ page, open }) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  const overview = inspector.getByRole("tab", { name: "Overview" });
  await expect(overview).toBeVisible();
  await overview.focus();
  await expect(overview).toBeFocused();
  const row = inspector.getByRole("button", { name: /Config, line 24/ });
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(inspector.getByTestId("inspector-name")).toHaveText("Config");
});

test("a file's Overview lists imports and used by; a row selects its file (#447)", async ({ page, open }) => {
  await open("inspector");
  await select(page, id(1));
  const inspector = page.locator('[data-region="inspector"]');
  await expect(inspector.getByTestId("edges-imports")).toContainText("Imports (");
  await expect(inspector.getByTestId("edges-usedBy")).toContainText("Used by (");
  const row = inspector.getByTestId("edge-row").first();
  const name = (await row.innerText()).trim();
  await row.click();
  await expect.poll(() => selected(page)).toBe(name.split("/").pop());
});
