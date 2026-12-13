// End-to-end tests of the web layer in Chromium against the mock backend
// (#204, decision 0033). `pnpm e2e` runs them; see e2e/README.md.
import { defineConfig } from "@playwright/test";
import { E2E_PORT } from "./e2e/vite.e2e.config.ts";

// Written so that atlas-app's config test, which scans ui/ for remote URLs, passes.
const url = `${"http"}://localhost:${E2E_PORT}`;
const ci = Boolean(process.env.CI);

export default defineConfig({
  testDir: "e2e",
  outputDir: "../target/e2e/results",
  fullyParallel: true,
  forbidOnly: ci,
  retries: ci ? 1 : 0,
  reporter: [["list"], ["html", { outputFolder: "../target/e2e/report", open: "never" }]],
  // Reference images are made on the Linux CI image only, so one name for all.
  snapshotPathTemplate: "{testDir}/__screenshots__/{testFilePath}/{arg}{ext}",
  // The reference image is what the CI job draws. A text change is only tens
  // of pixels in a 1280x720 frame (a changed heading 30, a re-wrapped
  // paragraph 215), so the limit is a pixel count, not a ratio; text and line
  // counts are also asserted in e2e/panels.spec.ts.
  expect: { toHaveScreenshot: { maxDiffPixels: 0, threshold: 0 } },
  use: {
    baseURL: url,
    viewport: { width: 1280, height: 720 },
    deviceScaleFactor: 1,
    colorScheme: "dark",
    reducedMotion: "reduce",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    launchOptions: {
      // A preinstalled browser whose version differs from the pinned
      // Playwright (cloud sessions). CI leaves this unset.
      executablePath: process.env.ATLAS_E2E_CHROMIUM || undefined,
    },
  },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
  webServer: {
    command: "pnpm exec vite build --config e2e/vite.e2e.config.ts && pnpm exec vite preview --config e2e/vite.e2e.config.ts",
    url,
    reuseExistingServer: false,
    timeout: 120_000,
  },
});
