import assert from "node:assert/strict";
import { test } from "node:test";
import type { NodeListFrame } from "../api/client.ts";
import {
  createLatest,
  formatBytes,
  formatCount,
  kindOfFileLabel,
  lensLine,
  middleEllipsis,
  startsGroup,
  symbolRowsOf,
} from "./overview.ts";

test("counts and sizes read the same on every machine", () => {
  assert.equal(formatCount(1234567), "1,234,567");
  assert.equal(formatBytes(900), "900 B");
  assert.equal(formatBytes(1536), "1.5 KB");
  assert.equal(formatBytes(90_000), "88 KB");
  assert.equal(formatBytes(5 * 1024 * 1024), "5.0 MB");
});

test("every kind of file names its shape", () => {
  assert.equal(kindOfFileLabel("source"), "Source, tower");
  assert.equal(kindOfFileLabel("test"), "Test, tower with hatched roof");
  assert.equal(kindOfFileLabel("asset"), "Asset, drum");
});

test("the Size lens says lines for text and bytes for an asset; Structure says nothing", () => {
  assert.equal(lensLine({ lens: "size", value: 1200 }, "source"), "1,200 lines of code");
  assert.equal(lensLine({ lens: "size", value: 90_000 }, "asset"), "88 KB on disk");
  assert.equal(lensLine({ lens: "structure", value: 1 }, "source"), null);
  assert.equal(lensLine({ lens: "size", value: null }, "source"), null);
});

test("a long path loses its middle, a short one is kept, code points stay whole", () => {
  assert.equal(middleEllipsis("src/main.rs"), "src/main.rs");
  const long = `${"a/".repeat(40)}file.rs`;
  const cut = middleEllipsis(long, 30);
  assert.equal(Array.from(cut).length, 30);
  assert.ok(cut.includes("…") && cut.endsWith("file.rs"));
  const emoji = "😀".repeat(100);
  assert.equal(Array.from(middleEllipsis(emoji, 20)).filter((c) => c === "😀").length, 19);
});

test("a symbol frame gives depth, kind, line and name", () => {
  const frame: NodeListFrame = {
    meta: { total: 3, valueUnit: "line" },
    rows: [
      { id: "0000000000000001", kind: "symbol", flags: (3 << 4) | 0, value: 1, name: "Counter" },
      { id: "0000000000000002", kind: "symbol", flags: (1 << 4) | 1, value: 6, name: "bump" },
      { id: "0000000000000003", kind: "symbol", flags: (15 << 4) | 0, value: 15, name: "?" },
    ],
  };
  const rows = symbolRowsOf(frame);
  assert.deepEqual(
    rows.map((r) => [r.name, r.subkind, r.depth, r.startLine]),
    [
      ["Counter", "struct", 0, 1],
      ["bump", "method", 1, 6],
      ["?", "function", 0, 15],
    ],
  );
});

test("a heavier rule goes above each class after the first row and after a class's methods", () => {
  const row = (subkind: string, depth: number) => ({
    id: "0",
    name: "n",
    subkind,
    startLine: 1,
    endLine: 1,
    depth,
  });
  const rows = [row("class", 0), row("method", 1), row("class", 0), row("method", 1), row("function", 0)];
  assert.deepEqual(
    rows.map((_, i) => startsGroup(rows, i)),
    [false, false, true, false, true],
  );
});

test("only the answer to the latest request is current", () => {
  const latest = createLatest();
  const a = latest.begin();
  const b = latest.begin();
  assert.equal(latest.current(a), false);
  assert.equal(latest.current(b), true);
});
