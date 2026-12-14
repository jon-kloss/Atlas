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
