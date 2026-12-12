import { defineConfig } from "vitest/config";

// DOM component tests only. The Node runner (`pnpm test:unit`) keeps
// `test/*.test.mjs` and `src/**/*.test.ts`; nothing under src/webmap/ or the
// wasm output in public/webmap/ is included here.
export default defineConfig({
  test: {
    environment: "happy-dom",
    include: ["src/**/*.dom.test.tsx"],
    setupFiles: ["test/setup-dom.ts"],
  },
});
