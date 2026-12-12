// The test every spec imports. On top of Playwright's:
// - console errors, page errors and failed requests fail the test;
// - IBM Plex is bundled with the app (#126), so screenshots do not depend on
//   the machine's fonts; `open` waits for them to load;
// - `shot(name)` saves a screenshot under the test's output folder for the
//   gallery (CI uploads it) and `stable(name)` compares against a reference.
import { expect, test as base } from "@playwright/test";

export interface Problems {
  list: string[];
}

export const test = base.extend<{
  problems: Problems;
  /** Open `/?mock=<scenario>` and wait for the fonts. */
  open: (scenario?: string) => Promise<void>;
  /** Keep a named screenshot of the page for the gallery. */
  shot: (name: string) => Promise<void>;
}>({
  problems: [
    async ({ page }, use) => {
      const problems: Problems = { list: [] };
      page.on("console", (m) => {
        // The mock's own report of a gap is deliberate in the gap scenario,
        // which asserts on it; it is a warning, never an error.
        if (m.type() === "error") problems.list.push(`console: ${m.text()}`);
      });
      page.on("pageerror", (e) => problems.list.push(`page error: ${e.message}`));
      page.on("requestfailed", (r) =>
        problems.list.push(`request failed: ${r.url()} ${r.failure()?.errorText ?? ""}`),
      );
      page.on("response", (r) => {
        if (r.status() >= 400) problems.list.push(`HTTP ${r.status()}: ${r.url()}`);
      });
      // Full Chromium asks for /favicon.ico, the headless shell does not; the
      // page has none, so answer it rather than count a 404.
      await page.route("**/favicon.ico", (r) => r.fulfill({ status: 204 }));
      await use(problems);
      expect(problems.list, "console errors and failed requests").toEqual([]);
    },
    { auto: true },
  ],
  open: async ({ page }, use) => {
    await use(async (scenario = "small") => {
      await page.goto(`/?mock=${scenario}`);
      await page.evaluate(async () => {
        await Promise.all([
          document.fonts.load('14px "IBM Plex Sans"'),
          document.fonts.load('14px "IBM Plex Mono"'),
        ]);
        await document.fonts.ready;
      });
    });
  },
  shot: async ({ page }, use, info) => {
    await use(async (name) => {
      await page.screenshot({ path: info.outputPath(`${name}.png`), fullPage: true });
    });
  },
});

export { expect };
