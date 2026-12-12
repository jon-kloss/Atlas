// The API client against each mock scenario, called from the page itself.
import { expect, test } from "./fixtures";

// e2eApi.js is built by e2e/vite.e2e.config.ts and shares the app's client.
async function run<T>(page: import("@playwright/test").Page, scenario: string, body: string) {
  await page.goto(`/?mock=${scenario}`);
  return page.evaluate<T>(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    ${body}
  })()`);
}

const collect = `
  const seen = [];
  const snapshot = await api.subscribe((e) => seen.push(e));
  await new Promise((r) => setTimeout(r, 300));
  return { snapshot, seen };
`;

test("small: subscribe returns the snapshot, then hello events after it, in order", async ({ page }) => {
  const r = await run<{ snapshot: { seq: number }; seen: { seq: number }[] }>(page, "small", collect);
  expect(r.snapshot).toEqual({ seq: 5 });
  // seq 4 is already in the snapshot and is dropped.
  expect(r.seen.map((e) => e.seq)).toEqual([6, 7]);
  expect(r.seen.every((e) => (e as { event?: { type: string } }).event?.type === "hello")).toBe(true);
});

test("empty: no repository is open, and the page says so", async ({ page, open, shot }) => {
  await open("empty");
  await expect(page.getByTestId("api-probe")).toContainText("no repository");
  await shot("empty");
});

test("empty: subscribe fails with noRepository", async ({ page }) => {
  const r = await run<string>(page, "empty", `try { await api.subscribe(() => {}); return "ok"; } catch (e) { return String(e); }`);
  expect(r).toContain("noRepository");
});

test("gap: events arrive and the jump in seq is reported once", async ({ page }) => {
  const warnings: string[] = [];
  page.on("console", (m) => m.type() === "warning" && warnings.push(m.text()));
  const r = await run<{ seen: { seq: number }[] }>(page, "gap", collect);
  expect(r.seen.map((e) => e.seq)).toEqual([2, 9]);
  expect(warnings.filter((w) => /gap/i.test(w))).toHaveLength(1);
});
