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

const collect = (expected: number) => `
  const seen = [];
  const snapshot = await api.subscribe((e) => seen.push(e));
  // The script is delivered a macrotask per event; wait for the last one.
  const want = ${expected};
  for (let i = 0; i < 200 && seen.length < want; i++) await new Promise((r) => setTimeout(r, 20));
  return { snapshot, seen };
`;

test("small: subscribe returns the snapshot, then the events after it, in order", async ({ page }) => {
  const r = await run<{ snapshot: { seq: number; lens: string }; seen: { seq: number; event: { type: string } }[] }>(
    page,
    "small",
    collect(2),
  );
  expect(r.snapshot.seq).toBe(5);
  expect(r.snapshot.lens).toBe("structure");
  // seq 4 is already in the snapshot and is dropped.
  expect(r.seen.map((e) => e.seq)).toEqual([6, 7]);
  expect(r.seen.map((e) => e.event.type)).toEqual(["hello", "lensChanged"]);
});

test("empty: no repository is open, and the page says so", async ({ page, open, shot }) => {
  await open("empty");
  await expect(page.getByTestId("api-probe")).toContainText("no repository");
  await shot("empty");
});

test("empty: subscribe works and only select fails with noRepository", async ({ page }) => {
  const r = await run<string>(
    page,
    "empty",
    `const s = await api.subscribe(() => {});
     try { await api.select("0000000000000001"); return "selected"; } catch (e) { return s.index.phase + " " + String(e); }`,
  );
  expect(r).toContain("noRepo");
  expect(r).toContain("noRepository");
});

test("gap: events arrive and the jump in seq is reported once per subscription", async ({ page }) => {
  const warnings: string[] = [];
  page.on("console", (m) => m.type() === "warning" && warnings.push(m.text()));
  const r = await run<{ seen: { seq: number }[] }>(page, "gap", collect(2));
  expect(r.seen.map((e) => e.seq)).toEqual([2, 9]);
  // Once per subscription: the page's own store (#124) subscribes too.
  expect(warnings.filter((w) => /gap/i.test(w))).toHaveLength(2);
});

test("small: a connection query answers a links frame through the page's client", async ({ page }) => {
  const r = await run<{ query: string; grain: string; rows: [string, string, string][] }>(
    page,
    "small",
    `const f = await api.getConnections("0000000000000001");
     return { query: f.meta.summary.query, grain: f.meta.grain,
              rows: f.rows.map((x) => [x.path, x.direction, x.edgeKind]) };`,
  );
  expect(r.query).toBe("connections");
  expect(r.grain).toBe("file");
  expect(r.rows[0]).toEqual(["src/lib.rs", "out", "imports"]);
});
