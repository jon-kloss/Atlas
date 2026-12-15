// Path between (#510): open Tools, switch to Path between, fill both slots
// from the selection, read the chain of files, see it lit and listed, swap,
// and ask a pair with no path. The mock's connections are in
// ui/src/api/mock/links.ts (lib.rs and main.rs depend on each other; the third
// file is reached only through a Possible edge, which paths leave out).
import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";

async function call<T>(page: Page, body: string): Promise<T> {
  return page.evaluate(`(async () => { await import("/e2eApi.js"); const api = window.__atlasApi; ${body} })()`) as Promise<T>;
}

const ids = ["0000000000000001", "0000000000000002", "0000000000000003"];

test("Path between: two slots from the selection, the chain lit, swap, no path", async ({ page, open, shot }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await open("links");
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  const panel = page.getByLabel("Tool panel");
  await panel.getByRole("radio", { name: "Path between" }).check();
  await expect(panel.getByText("Pick two nodes to see how they connect.")).toBeVisible();

  await call(page, `await api.select("${ids[1]}");`);
  await panel.getByRole("button", { name: "Use selection for From" }).click();
  await call(page, `await api.select("${ids[0]}");`);
  await panel.getByRole("button", { name: "Use selection for To" }).click();
  const summary = panel.getByTestId("path-summary");
  await expect(summary).toHaveText("src/lib.rs depends on src/main.rs, through each path below. 1 shortest path.".replace(/src\//g, ""));
  await expect(panel.getByRole("list", { name: "Files on path 1" }).getByRole("listitem")).toHaveCount(2);
  const legend = page.getByRole("group", { name: "Legend" }).getByTestId("legend-highlight");
  await expect(legend).toContainText("Path: lib.rs to main.rs, path 1");
  await expect(legend).toContainText("Lit: 2 files");
  await shot("tools-path-night");

  await panel.getByRole("button", { name: "Swap" }).click();
  await expect(summary).toHaveText(/^main\.rs depends on lib\.rs/);

  // The third file has no path to or from main.rs.
  await call(page, `await api.select("${ids[2]}");`);
  await panel.getByRole("button", { name: "Use selection for To" }).click();
  await expect(summary).toContainText("Both directions were tried.");
  await expect(legend).toHaveText("");
  // With Possible connections the guess shows up, and the path says how weak it is.
  await panel.getByRole("checkbox", { name: "Include Possible connections" }).check();
  await expect(summary).toContainText("depends on");
  await expect(panel.getByTestId("path-weakest")).toHaveText("Weakest link: possible");
  await expect(legend).toContainText("Lit: 2 files");
  await panel.getByRole("checkbox", { name: "Include Possible connections" }).uncheck();
  await expect(summary).toContainText("Both directions were tried.");
  // Both directions were tried: no offer to ask again the other way (#580).
  await expect(panel.getByRole("button", { name: /^Ask from / })).toHaveCount(0);

  // Closing the panel ends the tool's set; the focus on the selection (#536)
  // is lit again, and the plain lens comes back once it is cleared.
  await page.getByRole("navigation", { name: "Tool rail" }).getByRole("button", { name: "Tools" }).click();
  await expect(page.getByLabel("Tool panel")).toHaveCount(0);
  await expect.poll(() => call(page, "return (await api.getSnapshot()).focusLinks.lit != null;")).toBe(true);
  await call(page, "await api.clearSelection();");
  await expect.poll(() => call(page, "return (await api.getSnapshot()).highlight;")).toBeNull();
});
