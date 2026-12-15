// The mock's lens legends and tools tell one story (#587).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createMockBackend } from "./index.ts";

for (const name of ["links-many"]) {
  test(`${name}: lens class counts add up to the file count and match the tools`, async () => {
    const b = createMockBackend(name, (run) => run());
    const snap = await b.getSnapshot();
    const files = snap.index.done;
    const lenses = await b.listLenses();
    const classes = (id: string) => {
      const l = lenses.find((x) => x.id === id);
      assert.ok(l && l.scale.kind === "classes");
      return l.scale.classes.map((c) => c.files);
    };
    assert.equal(files, 27);
    const cycles = classes("cycles");
    const unused = classes("unused");
    assert.equal(cycles.reduce((n, x) => n + x, 0), files);
    assert.equal(unused.reduce((n, x) => n + x, 0), files);

    const ring = await b.listCycles(false, false);
    const sizes = ring.meta.summary.query === "cycles" ? ring.meta.summary.sizes : [];
    assert.equal(cycles[1], Math.min(files, sizes.reduce((n, x) => n + x, 0)));
    const un = await b.listUnused(true);
    if (un.meta.summary.query === "unused") {
      assert.equal(unused[2], un.meta.summary.files);
      assert.equal(unused[1], un.meta.summary.possiblyUnusedFiles);
    }
  });
}
