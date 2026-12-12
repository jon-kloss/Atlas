// The built page ships the Plex fonts and fetches nothing for them (#126).
// Builds into a temporary folder (about 0.2 s), so it does not depend on a
// `pnpm build` having run, and leaves dist/ alone.
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ui = fileURLToPath(new URL("..", import.meta.url));

test("the built app holds the Plex woff2 files and its CSS points only at them", () => {
  const out = mkdtempSync(join(tmpdir(), "atlas-dist-"));
  try {
    const vite = join(ui, "node_modules/vite/bin/vite.js");
    execFileSync(process.execPath, [vite, "build", "--outDir", out, "--emptyOutDir"], {
      cwd: ui,
      stdio: "pipe",
    });
    const assets = readdirSync(join(out, "assets"));
    const woff2 = assets.filter((f) => f.endsWith(".woff2"));
    assert.equal(woff2.length, 10, woff2.join(", "));
    assert.equal(assets.some((f) => /\.(woff|ttf|otf|eot)$/.test(f)), false);
    for (const family of ["ibm-plex-sans", "ibm-plex-mono"]) {
      assert.ok(woff2.some((f) => f.startsWith(`${family}-latin-400-normal`)), family);
    }

    const css = assets.filter((f) => f.endsWith(".css")).map((f) => readFileSync(join(out, "assets", f), "utf8")).join("\n");
    const urls = [...css.matchAll(/url\(([^)]+)\)/g)].map((m) => m[1].replace(/["']/g, ""));
    assert.ok(urls.length >= 10);
    for (const u of urls) {
      assert.ok(u.startsWith("/assets/") && u.endsWith(".woff2"), `unexpected url(${u})`);
      assert.ok(woff2.includes(u.slice("/assets/".length)), `${u} is not in dist/assets`);
    }
    assert.doesNotMatch(css, /https?:\/\/|\/\/fonts\.|@import/);
    // The boot script is a same-origin file, not inline.
    const html = readFileSync(join(out, "index.html"), "utf8");
    assert.match(html, /<script src="\/theme-boot\.js"><\/script>/);
    assert.doesNotMatch(html, /<script(?![^>]*\bsrc=)[^>]*>/);
    for (const f of ["ibm-plex-sans-OFL-1.1.txt", "ibm-plex-mono-OFL-1.1.txt"]) {
      assert.match(readFileSync(join(out, "licenses", f), "utf8"), /SIL OPEN FONT LICENSE Version 1\.1/);
    }
    assert.ok(readFileSync(join(out, "theme-boot.js"), "utf8").includes("__ATLAS_SHELL__"));
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});
