// Author names and addresses are personal data (docs/plan/m2-interface.md,
// "Personal data: authors"): a fixture, mock or end-to-end spec never holds a
// real address. This fails when a file there has an `@` followed by a domain
// other than example.invalid. Names cannot be checked by a rule; the mock's
// authors are "Author A", "Author B" and "Author C".

import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";

const here = import.meta.dirname;
const roots = [here, resolve(here, "../../../e2e"), resolve(here, "../../state"), resolve(here, "../../../../testdata")];
const SKIP = new Set(["node_modules", "reference", "references", "snapshots"]);
const TEXT = /\.(ts|tsx|json|md|txt|toml|mjs|js|css|html)$/;
const ADDRESS = /[A-Za-z0-9._+-]+@([A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+)/g;

function* files(dir: string): Generator<string> {
  for (const name of readdirSync(dir)) {
    if (SKIP.has(name)) continue;
    const p = join(dir, name);
    if (statSync(p).isDirectory()) yield* files(p);
    else if (TEXT.test(name)) yield p;
  }
}

test("no fixture, mock or e2e file holds an address outside example.invalid", () => {
  let seen = 0;
  for (const root of roots) {
    for (const file of files(root)) {
      seen += 1;
      if (file.endsWith("privacy.test.ts")) continue;
      for (const m of readFileSync(file, "utf8").matchAll(ADDRESS)) {
        assert.equal(m[1], "example.invalid", `${file} has an address at ${m[1]}`);
      }
    }
  }
  assert.ok(seen > 20, "the scan found the folders");
});

test("the history mock's authors are the invented ones", async () => {
  const { createMockHistory } = await import("./history.ts");
  const nodes = [
    { id: "0000000000000001", kind: "file", name: "a.rs", path: "src/a.rs" },
    { id: "0000000000000002", kind: "file", name: "b.rs", path: "src/b.rs" },
    { id: "0000000000000003", kind: "module", name: "src", path: "src" },
  ] as const;
  const api = createMockHistory(() => [...nodes], () => true, () => "ready");
  for (const n of nodes) {
    const info = await api.getHistory(n.id);
    assert.ok(info.authors.length > 0);
    for (const a of info.authors) assert.match(a.name, /^Author [A-C]$/);
    assert.equal(JSON.stringify(info).includes("@"), false);
  }
});
