// The Cycles and Unused tools (#509): choose a ring from the keyboard and see
// it lit and the legend say so, scope to folders, then Unused with its
// provisional note, its possibly unused group and Show all. The mock's
// connections are in ui/src/api/mock/links.ts (links-many: 27 files, a ring
// of 26, and unused rows).
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

const legend = (page: Page) => page.getByRole("group", { name: "Legend" });

test("Cycles: choose a ring, it is lit and listed; folders have none", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open("links-many");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await panel.getByRole("radio", { name: "Cycles" }).check();
  await expect(panel.getByTestId("cycles-summary")).toHaveText("1 ring of files, the largest with 26 members.");

  const ring = panel.getByRole("button", { name: /^Ring of 26 files/ });
  await ring.focus();
  await page.keyboard.press("Enter");
  await expect(ring).toHaveAttribute("aria-pressed", "true");
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Cycle of 26 files");
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Lit: 26 files");
  const members = panel.getByRole("list", { name: "Members, in the order of the loop" });
  await expect(members.getByRole("button")).toHaveCount(20);
  await panel.getByRole("button", { name: "Show all: 6 more" }).click();
  await expect(members.getByRole("button")).toHaveCount(26);
  await shot("tools-cycles-night");

  // Folders: none, and it says what that means. The light goes with the ring.
  await panel.getByRole("radio", { name: "Folders" }).check();
  await expect(panel.getByTestId("cycles-summary")).toContainText("No folders depend on each other");
  await expect(legend(page).getByTestId("legend-highlight")).toHaveText("");
  expect(await call(page, "return (await api.getSnapshot()).highlight;")).toBeNull();
});

test("Unused: provisional note, possibly unused apart, a row selects", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await open("links-many");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await panel.getByRole("radio", { name: "Unused" }).check();
  await expect(panel.getByTestId("unused-provisional")).toContainText("Provisional.");
  await expect(panel.getByTestId("unused-left-out")).toContainText("constants and statics");
  await expect(panel.getByTestId("unused-summary")).toHaveText("1 unused file and 22 unused symbols.");
  const symbols = panel.getByRole("list", { name: "Unused symbols (22)" });
  await expect(symbols.getByRole("button")).toHaveCount(20);
  await panel.getByRole("button", { name: "Show all: 2 more" }).click();
  await expect(symbols.getByRole("button")).toHaveCount(22);
  await expect(panel.getByRole("list", { name: "Possibly unused (1)" }).getByRole("button")).toHaveCount(1);
  await shot("tools-unused-night");

  const file = panel.getByRole("list", { name: "Unused files (1)" }).getByRole("button");
  await file.click();
  await expect
    .poll(() => call<string | null>(page, "return (await api.getSnapshot()).selection?.name ?? null;"))
    .toMatch(/^part/);
});
