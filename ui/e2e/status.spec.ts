// The status area, its notices and the parse-problem list (#136), in the
// browser against the mock backend, in both themes.
import { expect, test } from "./fixtures";

test("ready shows the file count and the parse-problem count; no AI state or agents", async ({
  page,
  open,
  shot,
}) => {
  await open("problems");
  const status = page.locator('[data-region="status"]');
  await expect(status.getByTestId("status-text")).toHaveText("Ready: 120 files");
  await expect(status.getByRole("button", { name: "5 parse problems" })).toBeVisible();
  await expect(status).not.toContainText(/\bAI\b|agent/i);
  await expect(page.getByTestId("status-fps")).toHaveCount(0);
  await shot("status-ready");
});

test("the indexing scenario ends at ready with the file count", async ({ page, open }) => {
  await open("indexing");
  await expect(page.getByTestId("status-text")).toHaveText("Ready: 120 files");
});

test("a list of 50,000 parse problems draws under 100 rows, scrolls, and a row selects its file", async ({
  page,
  open,
  shot,
}) => {
  await open("problems-many");
  await page.getByRole("button", { name: "50,000 parse problems" }).click();
  const list = page.getByTestId("problems-list");
  await expect(list).toBeVisible();
  const rows = list.getByRole("listitem");
  expect(await rows.count()).toBeLessThan(100);
  await shot("problems-open");
  await list.evaluate((el) => {
    el.scrollTop = 28 * 40_000;
  });
  await expect(list.getByText("file-40000.rs")).toBeVisible();
  expect(await rows.count()).toBeLessThan(100);
  await list.getByText("file-40000.rs").click();
  await expect(page.getByTestId("api-probe")).toBeVisible();
  const selected = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    return (await window.__atlasApi.getSnapshot()).selection?.name;
  })()`);
  expect(selected).toBe("file-40000.rs");
  await page.keyboard.press("Escape");
  await expect(list).toHaveCount(0);
});

test("a folder that is not a git repository shows the notice, and it can be dismissed", async ({
  page,
  open,
  shot,
}) => {
  await open("nogit");
  const notice = page.getByText(/Not a git repository/);
  await expect(notice).toHaveCount(1);
  await shot("notice-not-git");
  await page.getByRole("button", { name: "Dismiss" }).click();
  await expect(notice).toHaveCount(0);
  await expect(page.getByTestId("status-text")).toHaveText("Ready: 12 files");
});

test("low-power mode shows its notice", async ({ page, open }) => {
  await open("lowpower");
  await expect(page.getByText(/Low-power mode is on/)).toBeVisible();
});

for (const theme of ["night", "blueprint"] as const) {
  test(`the index error shows the message, the log path and a working rebuild (${theme})`, async ({
    page,
    open,
    shot,
  }) => {
    await open("error");
    if (theme === "blueprint") {
      await page.evaluate(`(async () => {
        await import("/e2eApi.js");
        await window.__atlasApi.setTheme("blueprint");
      })()`);
      await expect.poll(() => page.evaluate(() => document.documentElement.dataset.theme)).toBe("blueprint");
    }
    const alert = page.getByRole("alert");
    await expect(alert).toContainText("the cache folder is read-only");
    await expect(alert).toContainText("~/.cache/atlas/logs/index.log");
    await expect(page.getByRole("button", { name: "Index error" })).toBeVisible();
    await shot(`error-${theme}`);
    // The notice sits at the bottom edge: the centre of the window is clear.
    const box = await alert.boundingBox();
    const view = page.viewportSize()!;
    expect(box!.y).toBeGreaterThan(view.height / 2);
    if (process.env.CI) await expect(page).toHaveScreenshot(`status-error-${theme}.png`);
    await alert.getByRole("button", { name: "Rebuild index" }).click();
    await expect(alert).toHaveCount(0);
    await expect(page.getByTestId("status-text")).toHaveText(/^Ready/);
  });
}
