// The focus (#536, SDD 6.5) against the mock's `links` scenario: selecting a
// file lights what it uses and what uses it, the legend's first line says so,
// the Possible toggle adds the guessed connection, and Clear ends the focus
// and brings back a set the search kept.
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

const legend = (page: Page) => page.getByRole("group", { name: "Legend" });

async function call(page: Page, body: string): Promise<void> {
  await page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`);
}

test("a selection lights its connections; the legend says what, Possible adds one, Clear ends it", async ({
  page,
  open,
  shot,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links");
  // A set the search kept, then a selection lit over it.
  await call(page, `await api.setHighlight("Search: lib", ["0000000000000002"]);`);
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Search: lib.");
  await call(page, `await api.select("0000000000000001");`);
  const line = legend(page).getByTestId("legend-focus");
  await expect(line).toContainText("main.rs.");
  await expect(line).toContainText("Lit: what this uses (1 file) and what uses it (1 file). Dimmed: everything else.");
  await expect(legend(page).getByTestId("legend-highlight")).toHaveText("");
  await shot("focus-legend");
  // Possible connections: off by default; on, the guessed one is lit too.
  const toggle = line.getByTestId("legend-focus-possible");
  await expect(toggle).not.toBeChecked();
  // A controlled box: checked once Rust (here the mock) says so.
  await toggle.click();
  await expect(toggle).toBeChecked();
  await expect(line).toContainText("what this uses (2 files)");
  // Clear ends the focus (the selection goes) and the kept set is back.
  await line.getByRole("button", { name: "Clear focus" }).click();
  await expect(legend(page).getByTestId("legend-focus")).toHaveCount(0);
  await expect(legend(page).getByTestId("legend-highlight")).toContainText("Search: lib.");
});
