// Run with `pnpm test`. Checks the decoder and encoder against the frames
// the Rust side also reads and writes (frame.fixture.json).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  FrameKind,
  decodeBytes,
  decodeFile,
  decodeFrame,
  decodeLinks,
  encodeLinks,
  LINK_ROW_LEN,
  type LinkRow,
  decodeNodeList,
  decodeRects,
  encodeRects,
  decodeSpans,
  encodeFrame,
  encodeSpans,
  encodeNodeList,
  type NodeRow,
} from "./frame.ts";
import type { FileMeta, LinksMeta, SpansMeta } from "./bindings.ts";

interface Case {
  name: string;
  kind: "bytes" | "nodeList" | "spans" | "file" | "rects" | "links";
  meta: { mediaType?: string; total?: number; valueUnit?: string; count?: number; skipped?: string | null; classNames?: string[] } | FileMeta;
  text?: string;
  hex: string;
  payloadHex?: string;
  rows?: NodeRow[] | number[][] | LinkRow[];
}
const fixture = JSON.parse(readFileSync(new URL("./frame.fixture.json", import.meta.url), "utf8")) as {
  cases: Case[];
};

const unhex = (s: string) => Uint8Array.from(s.match(/../g) ?? [], (h) => parseInt(h, 16));
const hex = (b: Uint8Array) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");

for (const c of fixture.cases) {
  test(`decodes: ${c.name}`, () => {
    const bytes = unhex(c.hex);
    if (c.kind === "bytes") {
      const r = decodeBytes(bytes);
      assert.ok(r.ok);
      assert.deepEqual(r.value.meta, c.meta);
      assert.equal(hex(r.value.payload), c.payloadHex);
    } else if (c.kind === "file") {
      const r = decodeFile(bytes);
      assert.ok(r.ok);
      assert.deepEqual(r.value.meta, c.meta);
      assert.equal(r.value.text, (c.meta as FileMeta).hasText ? c.text : null);
    } else if (c.kind === "rects") {
      const r = decodeRects(bytes);
      assert.ok(r.ok);
      assert.deepEqual(r.value.meta, c.meta);
      const rows = c.rows as number[][];
      assert.deepEqual(Array.from(r.value.x), rows.map((x) => x[0]));
      assert.deepEqual(Array.from(r.value.y), rows.map((x) => x[1]));
      assert.deepEqual(Array.from(r.value.w), rows.map((x) => x[2]));
      assert.deepEqual(Array.from(r.value.h), rows.map((x) => x[3]));
      assert.deepEqual(Array.from(r.value.category), rows.map((x) => x[4]));
      assert.deepEqual(Array.from(r.value.kind), rows.map((x) => x[5]));
    } else if (c.kind === "links") {
      const r = decodeLinks(bytes);
      assert.ok(r.ok);
      assert.deepEqual(r.value.meta, c.meta);
      assert.deepEqual(r.value.rows, c.rows as LinkRow[]);
    } else if (c.kind === "spans") {
      const r = decodeSpans(bytes);
      assert.ok(r.ok);
      assert.deepEqual(r.value.meta, c.meta);
      const rows = c.rows as number[][];
      assert.deepEqual(Array.from(r.value.starts), rows.map((x) => x[0]));
      assert.deepEqual(Array.from(r.value.ends), rows.map((x) => x[1]));
      assert.deepEqual(Array.from(r.value.classes), rows.map((x) => x[2]));
    } else {
      const r = decodeNodeList(bytes);
      assert.ok(r.ok);
      assert.deepEqual(r.value.meta, c.meta);
      assert.deepEqual(r.value.rows, c.rows as NodeRow[]);
    }
  });

  // The page never sends a file frame (and serde writes `len` as `31.0`,
  // JavaScript as `31`): decoding is what matters there.
  // Rust writes the bounds as `0.0`, JavaScript as `0`: a rects frame is compared
  // after decoding too.
  // A links frame's metadata is written in struct order by Rust and in key
  // order in the fixture: it is compared after decoding too.
  if (c.kind === "file" || c.kind === "rects" || c.kind === "links") continue;
  test(`encodes: ${c.name}`, () => {
    const rows = c.rows as number[][];
    const out =
      c.kind === "bytes"
        ? encodeFrame(FrameKind.bytes, c.meta, unhex(c.payloadHex!))
        : c.kind === "spans"
          ? encodeSpans(c.meta as SpansMeta, rows.map((x) => x[0]), rows.map((x) => x[1]), rows.map((x) => x[2]))
          : encodeNodeList(c.meta as { total: number; valueUnit: string }, c.rows as NodeRow[]);
    assert.equal(hex(out), c.hex);
  });
}

test("the payload is a view, not a copy", () => {
  const bytes = unhex(fixture.cases[1].hex);
  const r = decodeFrame(bytes);
  assert.ok(r.ok);
  assert.equal(r.value.payload.buffer, bytes.buffer);
});

test("decoding accepts an ArrayBuffer and an offset view", () => {
  const bytes = unhex(fixture.cases[1].hex);
  const padded = new Uint8Array(bytes.length + 5);
  padded.set(bytes, 5);
  assert.ok(decodeBytes(padded.subarray(5)).ok);
  assert.ok(decodeBytes(bytes.buffer.slice(0) as ArrayBuffer).ok);
});

test("bad frames return an error value and never throw", () => {
  const good = unhex(fixture.cases[1].hex);
  for (let cut = 0; cut < good.length; cut++) assert.equal(decodeFrame(good.subarray(0, cut)).ok, false, `${cut}`);
  const edit = (f: (b: Uint8Array) => void) => {
    const b = good.slice();
    f(b);
    return decodeFrame(b);
  };
  assert.equal(edit((b) => (b[0] = 0x58)).ok, false);
  assert.equal(edit((b) => (b[4] = 2)).ok, false);
  assert.equal(edit((b) => (b[6] = 99)).ok, false);
  assert.equal(edit((b) => b.fill(255, 12, 16)).ok, false);
  assert.equal(edit((b) => (b[16] = 0x21)).ok, false);
  assert.equal(decodeFrame(Uint8Array.of(...good, 0)).ok, false);
  assert.equal(decodeNodeList(good).ok, false); // wrong kind
  assert.equal(decodeBytes(unhex(fixture.cases[3].hex)).ok, false);
});

test("bad node list payloads return an error value", () => {
  const rows = (fixture.cases[3].rows as NodeRow[]);
  const payloadOf = (b: Uint8Array) => {
    const r = decodeFrame(b);
    assert.ok(r.ok);
    return r.value.payload;
  };
  const good = encodeNodeList({ total: 4, valueUnit: "" }, rows);
  const payload = payloadOf(good).slice();
  const rebuild = (p: Uint8Array) => encodeFrame(FrameKind.nodeList, { total: 4, valueUnit: "" }, p);
  for (let cut = 0; cut < payload.length; cut++) assert.equal(decodeNodeList(rebuild(payload.subarray(0, cut))).ok, false, `${cut}`);
  const kind = payload.slice();
  kind[4 + 8] = 200;
  assert.equal(decodeNodeList(rebuild(kind)).ok, false);
  const huge = payload.slice();
  huge.fill(255, 0, 4);
  assert.equal(decodeNodeList(rebuild(huge)).ok, false);
  assert.equal(decodeNodeList(rebuild(Uint8Array.of(...payload, 0))).ok, false);
});

test("100,000 rows decode quickly with exact ids", () => {
  const n = 100_000;
  const rows: NodeRow[] = Array.from({ length: n }, (_, i) => ({
    id: (BigInt.asUintN(64, BigInt(i) * 0x9e3779b97f4a7c15n) | (1n << 63n)).toString(16).padStart(16, "0"),
    kind: "file",
    flags: i & 255,
    value: i,
    name: `src/dir${i % 97}/file-${i}.rs`,
  }));
  const bytes = encodeNodeList({ total: n, valueUnit: "lines" }, rows);
  const best = (data: Uint8Array, runs: number) => {
    let min = Infinity;
    for (let k = 0; k < runs; k++) {
      const t0 = performance.now();
      const out = decodeNodeList(data);
      min = Math.min(min, performance.now() - t0);
      assert.ok(out.ok);
    }
    return min;
  };
  const r = decodeNodeList(bytes);
  assert.ok(r.ok);
  assert.equal(r.value.rows.length, n);
  assert.deepEqual(r.value.rows[n - 1], rows[n - 1]);
  assert.deepEqual(r.value.rows[54321], rows[54321]);
  assert.ok(rows.every((x, i) => r.value.rows[i].id === x.id));
  // Wall-clock bounds must survive a loaded machine: take the best of several
  // runs, check scaling against a 10,000-row decode (a quadratic decode shows
  // as 100x or more, linear as 10 to 20x), and keep a wide absolute ceiling
  // (idle runs take about 40 ms).
  const small = encodeNodeList({ total: n / 10, valueUnit: "lines" }, rows.slice(0, n / 10));
  const msSmall = best(small, 7);
  const ms = best(bytes, 5);
  console.log(`decode of ${n} rows: ${ms.toFixed(1)} ms (10,000 rows: ${msSmall.toFixed(2)} ms)`);
  assert.ok(ms < 500, `${ms} ms`);
  assert.ok(ms < Math.max(msSmall, 0.5) * 80, `${ms} ms for ${n} rows against ${msSmall} ms for ${n / 10}`);
});

test("metadata of the wrong shape is an error value", () => {
  for (const meta of [null, [], { mediaType: 5 }, {}]) {
    assert.equal(decodeBytes(encodeFrame(FrameKind.bytes, meta, new Uint8Array())).ok, false);
  }
  for (const meta of [null, { total: "1", valueUnit: "" }, { total: 1 }]) {
    assert.equal(decodeNodeList(encodeFrame(FrameKind.nodeList, meta, new Uint8Array(4))).ok, false);
  }
});

test("encodeNodeList refuses malformed rows", () => {
  const row = { id: "0000000000000001", kind: "file", flags: 0, value: 0, name: "a" } as const;
  const m = { total: 1, valueUnit: "" };
  assert.throws(() => encodeNodeList(m, [{ ...row, id: "xyz" }]), RangeError);
  assert.throws(() => encodeNodeList(m, [{ ...row, kind: "bogus" as never }]), RangeError);
});

test("bad spans frames return an error value and never throw", () => {
  const good = unhex(fixture.cases.find((c) => c.kind === "spans" && c.rows!.length > 0)!.hex);
  for (let cut = 0; cut < good.length; cut++) assert.equal(decodeSpans(good.subarray(0, cut)).ok, false, `${cut}`);
  assert.equal(decodeSpans(Uint8Array.of(...good, 0)).ok, false);
  assert.equal(decodeSpans(unhex(fixture.cases[0].hex)).ok, false); // wrong kind
  const meta = { count: 2, skipped: null, classNames: ["a"] };
  assert.equal(decodeSpans(encodeFrame(FrameKind.spans, meta, new Uint8Array(12))).ok, false); // count vs payload
  assert.equal(decodeSpans(encodeFrame(FrameKind.spans, { ...meta, classNames: [1] }, new Uint8Array(24))).ok, false);
});

test("encodeRects round-trips through decodeRects", () => {
  const meta = { bounds: [0, -30, 100, 20] as [number, number, number, number], generation: 3, regions: true, simplified: false };
  const r = decodeRects(encodeRects(meta, [[1, 2, 3.5, 4, 9, 0]]));
  assert.ok(r.ok);
  assert.deepEqual(r.value.meta, { ...meta, count: 1 });
  assert.deepEqual([r.value.x[0], r.value.y[0], r.value.w[0], r.value.h[0], r.value.category[0], r.value.kind[0]], [1, 2, 3.5, 4, 9, 0]);
});

test("bad rects frames return an error value and never throw", () => {
  const good = unhex(fixture.cases.find((c) => c.kind === "rects" && c.rows!.length > 0)!.hex);
  for (let cut = 0; cut < good.length; cut++) assert.equal(decodeRects(good.subarray(0, cut)).ok, false, `${cut}`);
  assert.equal(decodeRects(Uint8Array.of(...good, 0)).ok, false);
  assert.equal(decodeRects(unhex(fixture.cases[0].hex)).ok, false); // wrong kind
  const meta = { bounds: [0, 0, 1, 1], count: 2, generation: 0, regions: false, simplified: false };
  assert.equal(decodeRects(encodeFrame(FrameKind.rects, meta, new Uint8Array(20))).ok, false); // count vs payload
  assert.equal(decodeRects(encodeFrame(FrameKind.rects, { ...meta, bounds: [0, 0, 1] }, new Uint8Array(40))).ok, false);
  assert.equal(decodeRects(encodeFrame(FrameKind.rects, { ...meta, bounds: [0, 0, 1, null] }, new Uint8Array(40))).ok, false);
});

test("links frames round trip through the encoder", () => {
  for (const c of fixture.cases.filter((x) => x.kind === "links")) {
    const out = encodeLinks(c.meta as unknown as LinksMeta, c.rows as LinkRow[]);
    const r = decodeLinks(out);
    assert.ok(r.ok);
    assert.deepEqual(r.value.meta, c.meta);
    assert.deepEqual(r.value.rows, c.rows);
    // Same payload bytes as Rust's.
    const rust = decodeFrame(unhex(c.hex));
    const ours = decodeFrame(out);
    assert.ok(rust.ok && ours.ok);
    assert.equal(hex(ours.value.payload), hex(rust.value.payload));
  }
});

test("bad links payloads return an error value", () => {
  const c = fixture.cases.find((x) => x.kind === "links" && (x.rows as LinkRow[]).length > 0)!;
  const meta = c.meta as unknown as LinksMeta;
  const good = decodeFrame(encodeLinks(meta, c.rows as LinkRow[]));
  assert.ok(good.ok);
  const payload = good.value.payload.slice();
  const rebuild = (p: Uint8Array) => encodeFrame(FrameKind.links, meta, p);
  for (let cut = 0; cut < payload.length; cut++) assert.equal(decodeLinks(rebuild(payload.subarray(0, cut))).ok, false, `${cut}`);
  for (const [byte, value] of [[8, 200], [9, 3], [10, 14], [11, 5], [13, 3]]) {
    const p = payload.slice();
    p[4 + byte] = value;
    assert.equal(decodeLinks(rebuild(p)).ok, false, `${byte}`);
  }
  assert.equal(decodeLinks(rebuild(Uint8Array.of(...payload, 0))).ok, false);
  assert.equal(decodeLinks(encodeFrame(FrameKind.links, { total: 0 }, payload)).ok, false);
  assert.equal(decodeLinks(unhex(fixture.cases[3].hex)).ok, false); // a node list
  assert.equal(LINK_ROW_LEN, 28);
  const row = (c.rows as LinkRow[])[0];
  assert.throws(() => encodeLinks(meta, [{ ...row, id: "xyz" }]), RangeError);
  assert.throws(() => encodeLinks(meta, [{ ...row, edgeKind: "nope" as LinkRow["edgeKind"] }]), RangeError);
  assert.throws(() => encodeLinks(meta, [{ ...row, depth: 256 }]), RangeError);
  assert.throws(() => encodeLinks(meta, [{ ...row, count: -1 }]), RangeError);
});
