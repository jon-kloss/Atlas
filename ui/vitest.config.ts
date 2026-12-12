import { defineConfig } from "vitest/config";

// DOM component tests only. The Node runner (`pnpm test:unit`) keeps
// `test/*.test.mjs` and `src/**/*.test.ts`. Only the include pattern below is
// picked up, so the map comparison page and its generated files are left out.
export default defineConfig({
  test: {
    environment: "happy-dom",
    include: ["src/**/*.dom.test.tsx"],
    setupFiles: ["test/setup-dom.ts"],
  },
});
