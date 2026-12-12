// The page's store (#124): commands called from the page change what it
// shows only through the events that come back, and a reload reconnects.
import { expect, test } from "./fixtures";

async function call(page: import("@playwright/test").Page, body: string) {
  return page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    ${body}
  })()`);
}

test("commands from the page change the store through events", async ({ page, open, shot }) => {
  await open("small");
  const probe = page.getByTestId("api-probe");
  await expect(probe).toHaveText("seq 7, lens size, repository small");
  await call(page, `await api.setLens("structure");`);
  await expect(probe).toHaveText("seq 8, lens structure, repository small");
  // The same value again: no event, nothing changes.
  await call(page, `await api.setLens("structure");`);
  await call(page, `await api.setMode("2d"); await api.select("0000000000000001");`);
  await expect(probe).toHaveText("seq 10, lens structure, repository small");
  await shot("store-after-commands");
});

test("an unknown node is refused and the store keeps its state", async ({ page, open }) => {
  await open("small");
  const probe = page.getByTestId("api-probe");
  await expect(probe).toHaveText("seq 7, lens size, repository small");
  const r = await call(page, `try { await api.select("00000000000000ff"); return "ok"; } catch (e) { return String(e); }`);
  expect(r).toContain("notFound");
  await expect(probe).toHaveText("seq 7, lens size, repository small");
});

test("a reload connects again from a fresh snapshot", async ({ page, open }) => {
  await open("small");
  await expect(page.getByTestId("api-probe")).toHaveText("seq 7, lens size, repository small");
  await page.reload();
  await expect(page.getByTestId("api-probe")).toHaveText("seq 7, lens size, repository small");
});
