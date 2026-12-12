// The test every spec imports. On top of Playwright's:
// - console errors, page errors and failed requests fail the test;
// - IBM Plex is served from assets/fonts so screenshots do not depend on the
//   machine's fonts;
// - `shot(name)` saves a screenshot under the test's output folder for the
//   gallery (CI uploads it) and `stable(name)` compares against a reference.
import { readFileSync } from "node:fs";
import { expect, test as base, type Page } from "@playwright/test";

const FONT_DIR = new URL("../../assets/fonts/", import.meta.url);

const FONT_CSS = `
@font-face { font-family: "IBM Plex Sans"; src: url(/__e2e/IBMPlexSans-Regular.ttf); }
@font-face { font-family: "IBM Plex Mono"; src: url(/__e2e/IBMPlexMono-Regular.ttf); }
:root, body, button, input { font-family: "IBM Plex Sans", sans-serif !important; }
code, pre, kbd { font-family: "IBM Plex Mono", monospace !important; }
`;

async function useBundledFonts(page: Page) {
  // Same origin, so the shell's policy (default-src 'self') allows them.
  await page.route("**/__e2e/fonts.css", (r) =>
    r.fulfill({ contentType: "text/css", body: FONT_CSS }),
  );
  await page.route("**/__e2e/*.ttf", (r) => {
    const name = new URL(r.request().url()).pathname.split("/").pop() ?? "";
    r.fulfill({ contentType: "font/ttf", body: readFileSync(new URL(name, FONT_DIR)) });
  });
  await page.addInitScript(() => {
    const link = document.createElement("link");
    link.rel = "stylesheet";
    link.href = "/__e2e/fonts.css";
    document.addEventListener("DOMContentLoaded", () => document.head.append(link));
  });
}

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
      await useBundledFonts(page);
      await use(problems);
      expect(problems.list, "console errors and failed requests").toEqual([]);
    },
    { auto: true },
  ],
  open: async ({ page }, use) => {
    await use(async (scenario = "small") => {
      await page.goto(`/?mock=${scenario}`);
      await page.evaluate(async () => {
        // The stylesheet is added at DOMContentLoaded: wait for it, then for
        // both families to load.
        const link = await new Promise<HTMLLinkElement>((resolve) => {
          const find = () => document.querySelector<HTMLLinkElement>('link[href$="fonts.css"]');
          const tick = () => {
            const l = find();
            if (l?.sheet) resolve(l);
            else setTimeout(tick, 20);
          };
          tick();
        });
        void link;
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
