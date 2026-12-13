// Repository text (names, paths, signatures) is inserted as text, never as
// HTML (SDD 18.8, 20): nothing in src/ may use dangerouslySetInnerHTML or
// write innerHTML (#138).
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) yield* files(p);
    else if (/\.(ts|tsx|js|jsx|mjs)$/.test(name)) yield p;
  }
}

test("no source file sets HTML from a string", () => {
  const offenders = [];
  for (const f of files("src")) {
    // This test and the tests that mention the word as data are not source.
    if (/\.(dom\.)?test\.(ts|tsx|mjs)$/.test(f)) continue;
    const text = readFileSync(f, "utf8");
    if (/dangerouslySetInnerHTML|\.innerHTML\s*=|insertAdjacentHTML/.test(text)) offenders.push(f);
  }
  assert.deepEqual(offenders, []);
});
