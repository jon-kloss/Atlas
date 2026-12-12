// Build and preview server for the end-to-end tests: the app's own Vite
// config plus the shell's content security policy for the bundled page, read
// from tauri.conf.json so the two cannot drift. A violation shows in the
// console and fails the test.
//
// It builds into dist-e2e (the shipped dist/ is untouched) with one extra
// entry, e2eApi.js, that re-exports the API client. It shares its chunk with
// the page, so a test that imports it talks to the same client the app uses.
import { readFileSync } from "node:fs";
import { defineConfig, mergeConfig } from "vite";
import base from "../vite.config.ts";

export const E2E_PORT = 5174;

const conf = JSON.parse(
  readFileSync(new URL("../../crates/atlas-app/tauri.conf.json", import.meta.url), "utf8"),
) as { app: { security: { csp: string } } };

const headers = {
  "Content-Security-Policy": conf.app.security.csp,
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Embedder-Policy": "require-corp",
};

export default mergeConfig(
  base,
  defineConfig({
    build: {
      outDir: "dist-e2e",
      rolldownOptions: {
        input: { e2eApi: "e2e/api-entry.ts" },
        output: { entryFileNames: "[name].js" },
      },
    },
    preview: { port: E2E_PORT, strictPort: true, host: "localhost", headers },
  }),
);
