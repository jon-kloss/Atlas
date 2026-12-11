import { defineConfig } from "vite";

// The Tauri shell (crates/atlas-app) loads this page from the dev server in
// `tauri dev` and from `dist/` in a bundled build. Nothing is fetched from
// the network at run time.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    host: "localhost",
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
  },
});
