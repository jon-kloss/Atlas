// Author names and e-mail addresses from analysed repositories are personal
// data (docs/plan/m2-interface.md, "Personal data: authors"; #558). Fixtures,
// mocks, goldens and e2e files use invented authors only, with addresses
// under example.invalid. This fails on any address with another domain in
// testdata/, ui/src/api/mock/ or ui/e2e/ (reference screenshots are images
// drawn from the mock, so they hold nothing the mock does not).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const repo = fileURLToPath(new URL("../..", import.meta.url));
const roots = [join(repo, "testdata"), join(repo, "ui", "src", "api", "mock"), join(repo, "ui", "e2e")];
const text = /\.(ts|tsx|mjs|js|json|toml|txt|md|csv|rs|py)$/;
const address = /[A-Za-z0-9._%+-]+@((?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,})/g;

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) yield* files(p);
    else if (text.test(name)) yield p;
  }
}

/** Every address in `s` whose domain is not example.invalid. */
export function foreignAddresses(s) {
  return [...s.matchAll(address)].filter((m) => m[1].toLowerCase() !== "example.invalid").map((m) => m[0]);
}

test("the address check tells invented addresses from real ones", () => {
  assert.deepEqual(foreignAddresses("Author A <a@example.invalid>"), []);
  assert.deepEqual(foreignAddresses("x a.b@mail.example.com y"), ["a.b@mail.example.com"]);
  assert.deepEqual(foreignAddresses('import { test } from "@playwright/test";'), []);
});

test("fixtures, mocks, goldens and e2e files hold no real e-mail address", () => {
  const hits = [];
  for (const root of roots) {
    for (const f of files(root)) {
      for (const a of foreignAddresses(readFileSync(f, "utf8"))) hits.push(`${f.slice(repo.length)}: ${a}`);
    }
  }
  assert.deepEqual(hits, []);
});
