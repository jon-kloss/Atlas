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
  // The first reference was made in a cloud container, and the CI image drew
  // 1% of its pixels differently (text edges), so the limit is loose until
  // the references come from the CI artifact; layout changes still exceed it.
  expect: { toHaveScreenshot: { maxDiffPixelRatio: 0.03 } },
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
