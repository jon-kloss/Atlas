// Opening a repository (#125) as the page sees it: the store follows the
// index state through each stage to ready, and the repository commands
// answer as Rust's do.
import { expect, test } from "./fixtures";

async function call(page: import("@playwright/test").Page, body: string) {
  return page.evaluate(`(async () => {
    await import("/e2eApi.js");
    const api = window.__atlasApi;
    ${body}
  })()`);
}

test("the index state reaches ready and a rebuild runs again", async ({ page, open, shot }) => {
  await open("indexing");
  const probe = page.getByTestId("api-probe");
  await expect(probe).toHaveText("seq 7, lens structure, repository small");
  const index = () => call(page, `const s = await api.getSnapshot(); return s.index.phase + " " + s.index.done;`);
  expect(await index()).toBe("ready 120");
  const refused = await call(page, `try { await api.openRepository("~/other"); return "ok"; } catch (e) { return String(e); }`);
  expect(refused).toContain("refused");
  await call(page, `await api.rebuildIndex();`);
  await expect(probe).toHaveText("seq 9, lens structure, repository small");
  expect(await index()).toBe("ready 120");
  await shot("indexing-ready");
});

test("with no repository, a rebuild is refused and a folder opens", async ({ page, open }) => {
  await open("empty");
  const probe = page.getByTestId("api-probe");
  const r = await call(page, `try { await api.rebuildIndex(); return "ok"; } catch (e) { return String(e); }`);
  expect(r).toContain("noRepository");
  await call(page, `await api.openRepository("~/src/atlas");`);
  await expect(probe).toContainText("repository atlas");
});
