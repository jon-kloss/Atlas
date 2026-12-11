import { defineConfig } from "vite";

// The Tauri shell (crates/atlas-app) loads this page from the dev server in
// `tauri dev` and from `dist/` in a bundled build. Nothing is fetched from
// the network at run time.
//
// Two pages: index.html is the shell's interface. webmap.html is the M0
// in-webview map comparison (#16), loaded only by `atlas-app --webmap` or
// `--bench webmap-frame`; its WebAssembly module lives in public/webmap/.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    host: "localhost",
    // Cross-origin isolation, as tauri.conf.json sends for the bundled page:
    // without it WebKit rounds performance.now() to 1 ms (#12).
    headers: {
      "Cross-Origin-Opener-Policy": "same-origin",
      "Cross-Origin-Embedder-Policy": "require-corp",
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    rolldownOptions: {
      // Paths relative to this folder (the Vite root).
      input: {
        main: "index.html",
        webmap: "webmap.html",
      },
    },
  },
});
