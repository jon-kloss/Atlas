// The Connections tab (#448) in the browser against the mock backend's
// `links` scenario: groups by direction and kind, the Possible toggle, and a
// row that opens the Code tab.
import { expect, test } from "./fixtures";

test("the Connections tab lists what a file uses and what uses it, and a row opens the code", async ({
  page,
  open,
  shot,
}) => {
  await open("links");
  // The first file of the mock's cycle: it has connections out and in.
  await page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    const cycle = await api.listCycles(false, false);
    await api.select(cycle.rows[0].id);
  })()`);
  const inspector = page.locator('[data-region="inspector"]');
  await inspector.getByRole("tab", { name: "Connections" }).click();
  await expect(inspector.getByTestId("connections-direction").first()).toContainText("This uses");
  await expect(inspector.getByTestId("connections-direction")).toContainText(["This uses", "Used by"]);
  await expect(inspector.getByTestId("connections-group").first()).toContainText(/\d+ files?, \d+ references?/);
  await shot("connections-tab");
  await inspector.getByTestId("connections-possible").check();
  await expect(inspector.getByTestId("connections-possible")).toBeChecked();
  await inspector.getByTestId("connections-row").first().click();
  await expect(inspector.getByRole("tab", { name: "Code" })).toHaveAttribute("aria-selected", "true");
});
