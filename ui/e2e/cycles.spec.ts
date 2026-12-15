// The Cycles and Unused tools (#509): choose a ring from the keyboard and see
// it lit and the legend say so, scope to folders, then Unused with its
// provisional note, its possibly unused group and Show all. The mock's
// connections are in ui/src/api/mock/links.ts (links-many: 27 files, a ring
// of 12 and others, and unused rows).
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
  await expect(panel.getByTestId("cycles-summary")).toHaveText("4 rings of files, the largest with 12 members.");

  const ring = panel.getByRole("button", { name: /^Ring of 12 files/ });
  await ring.focus();
  await page.keyboard.press("Enter");
  await expect(ring).toHaveAttribute("aria-pressed", "true");
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Cycle of 12 files");
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Lit: 12 files");
  const members = panel.getByRole("list", { name: "Members, in the order of the loop" });
  await expect(members.getByRole("button")).toHaveCount(12);
  await expect(panel.getByTestId("cycle-lit")).toHaveText("12 members are lit on the map.");
  await expect(panel.getByText("Also in the ring")).toBeVisible();
  await shot("tools-cycles-night");

  // Clear in the legend puts the ring back.
  await legend(page).getByRole("button", { name: /clear/i }).click();
  await expect(ring).toHaveAttribute("aria-pressed", "false");
  await expect(panel.getByTestId("cycle-members")).toHaveCount(0);

  // Folders: rings with full paths. The light goes with the ring.
  await ring.click();
  await panel.getByRole("radio", { name: "Folders" }).check();
  await expect(panel.getByTestId("cycles-summary")).toHaveText("3 rings of folders, the largest with 3 members.");
  await expect(panel.getByRole("button", { name: /^Ring of 3 folders, starting at crates\// })).toBeVisible();
  await expect(legend(page).getByTestId("legend-highlight")).toHaveText("");
  expect(await call(page, "return (await api.getSnapshot()).highlight;")).toBeNull();

  // Esc with the focus in the panel closes it and the rail button has the focus.
  const radio = panel.getByRole("radio", { name: "Folders" });
  await radio.focus();
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
  await expect(page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" })).toBeFocused();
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
  await expect(panel.getByRole("list", { name: "Possibly unused (31)" }).getByRole("button")).toHaveCount(20);
  await panel.getByRole("button", { name: "Show all: 11 more" }).click();
  await expect(panel.getByRole("list", { name: "Possibly unused (31)" }).getByRole("button")).toHaveCount(31);
  await shot("tools-unused-night");

  const file = panel.getByRole("list", { name: "Unused files (1)" }).getByRole("button");
  await file.click();
  await expect
    .poll(() => call<string | null>(page, "return (await api.getSnapshot()).selection?.name ?? null;"))
    .toMatch(/^part/);
  // A symbol row resolves too.
  await symbols.getByRole("button").first().click();
  await expect
    .poll(() => call<string | null>(page, "return (await api.getSnapshot()).selection?.name ?? null;"))
    .toBe("util::helper_1");
});

test("docked rail: a folder ring with nothing on the map says why none is lit (#577)", async ({ page, open }) => {
  await page.addInitScript(() => {
    (window as unknown as { __ATLAS_SHELL__: unknown }).__ATLAS_SHELL__ = { layout: "docked", region: "rail", reason: "forced", detail: "--layout docked", notice: false };
  });
  await page.setViewportSize({ width: 352, height: 752 });
  await open("links-many");
  const rail = page.getByRole("navigation", { name: "Tool rail" });
  await rail.getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await panel.getByRole("radio", { name: "Cycles" }).check();
  await panel.getByRole("radio", { name: "Folders" }).check();
  await panel.getByRole("button", { name: /^Ring of 3 folders, starting at crates\/core\/src\/graph/ }).click();
  await expect(panel.getByTestId("cycle-lit")).toHaveText("0 members are lit on the map. 3 not on the map, so nothing is lit.");
  // Esc on the rail button closes the panel.
  await rail.getByRole("button", { name: "Tools" }).focus();
  await page.keyboard.press("Escape");
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
});
