// Connections in the open repository (#422), as the page sees them: the
// status line says while a change on disk is still being followed through
// the connections, and the mirrored state carries their phase.
import { expect, test } from "./fixtures";

test("ready says when connections are updating, and the state mirrors them", async ({ page, open }) => {
  await open("links");
  await expect(page.getByTestId("status-text")).toHaveText("Ready: 120 files, updating connections");
  const links = await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const s = await window.__atlasApi.getSnapshot();
    return s.links.phase + " " + s.links.measuresCurrent + " " + s.links.generation;
  })()`);
  expect(links).toBe("updating false 3");
});

// The Overview shows 20 rows of a kind and says how many it leaves out (#447, #480).
// The first file of the scenario imports 22 files. "Show all" opens the
// Connections tab once it exists (#448); until then there is no button.
test("an Overview with more than 20 rows of a kind says so and offers Show all when it can", async ({ page, open }) => {
  await open("links-many");
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    await window.__atlasApi.select("0000000000000001");
  })()`);
  const inspector = page.locator('[data-region="inspector"]');
  const imports = inspector.getByTestId("edges-imports");
  await expect(imports.getByTestId("edge-row")).toHaveCount(20);
  await expect(imports).toContainText("Showing the first 20 of 22");
  const tabs = await inspector.getByRole("tab").allTextContents();
  const showAll = imports.getByTestId("edges-show-all");
  if (tabs.includes("Connections")) {
    await showAll.click();
    await expect(inspector.getByRole("tab", { name: "Connections" })).toHaveAttribute("aria-selected", "true");
  } else {
    await expect(showAll).toHaveCount(0);
  }
});
