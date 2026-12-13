// Decision 0036: the interface has no compass. Nothing in ui/src may use the
// word, in any case. `src/api/bindings.ts` is generated from the Rust doc
// comments and is left out; it holds no user-facing text.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../src", import.meta.url));
const skip = new Set([join(root, "api", "bindings.ts")]);

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) yield* files(p);
    else if (/\.(ts|tsx|css|json|html|mjs)$/.test(name) && !skip.has(p)) yield p;
  }
}

test("no file under ui/src mentions a compass", () => {
  const hits = [];
  for (const f of files(root)) if (/compass/i.test(readFileSync(f, "utf8"))) hits.push(f);
  assert.deepEqual(hits, []);
});
