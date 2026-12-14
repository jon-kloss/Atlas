// The binary frame (SDD 18.8): header, JSON metadata, raw payload.
// Layout and rules: crates/atlas-api/src/frame.rs. Both sides are tested
// against frame.fixture.json. No dependencies, and no non-erasable
// TypeScript, so Node's test runner loads it (the ui/src/shell.ts rule).

import type {
  BytesMeta,
  Confidence,
  Direction,
  EdgeKind,
  FileMeta,
  LinksMeta,
  MinimapMeta,
  NodeId,
  NodeKind,
  NodeListMeta,
  SpansMeta,
  UnusedLevel,
} from "./bindings.ts";

export const MAGIC = [0x41, 0x54, 0x4c, 0x46]; // "ATLF"
export const VERSION = 1;
export const HEADER_LEN = 16;
export const ROW_LEN = 16;
export const SPAN_LEN = 12;
export const RECT_LEN = 20;
export const LINK_ROW_LEN = 28;

/** Frame kinds, as the numbers in the header. */
export const FrameKind = { bytes: 1, nodeList: 2, spans: 3, file: 4, rects: 5, links: 6 } as const;
export type FrameKindValue = (typeof FrameKind)[keyof typeof FrameKind];

// In the order of atlas_core::NodeKind's numbers.
const NODE_KINDS: readonly NodeKind[] = [
  "region",
  "unit",
  "module",
  "file",
  "symbol",
  "entry",
  "external",
  "resource",
];

export type Decoded<T> = { ok: true; value: T } | { ok: false; error: string };

export interface RawFrame {
  kind: number;
  meta: unknown;
  /** A view into the input buffer: no copy. Keep the buffer alive while used. */
  payload: Uint8Array;
}

export interface NodeRow {
  id: NodeId;
  kind: NodeKind;
  flags: number;
  value: number;
  /** Repository text: insert as text, never as HTML. */
  name: string;
}

export interface NodeListFrame {
  meta: NodeListMeta;
  rows: NodeRow[];
}

const fail = <T>(error: string): Decoded<T> => ({ ok: false, error });

/** Splits and checks one frame. Never throws. */
export function decodeFrame(input: ArrayBuffer | Uint8Array): Decoded<RawFrame> {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
  if (bytes.length < HEADER_LEN) return fail("frame is truncated");
  for (let i = 0; i < 4; i++) if (bytes[i] !== MAGIC[i]) return fail("not a frame: wrong magic");
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const version = v.getUint16(4, true);
  if (version !== VERSION) return fail(`unsupported frame version ${version}`);
  const kind = v.getUint16(6, true);
  if (kind < FrameKind.bytes || kind > FrameKind.links) {
    return fail(`unknown frame kind ${kind}`);
  }
  const m = v.getUint32(8, true);
  const p = v.getUint32(12, true);
  const total = HEADER_LEN + m + p; // below 2^33: exact in a double
  if (bytes.length < total) return fail("frame is truncated");
  if (bytes.length > total) return fail("bytes after the payload");
  let meta: unknown;
  try {
    meta = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes.subarray(HEADER_LEN, HEADER_LEN + m)));
  } catch {
    return fail("bad frame metadata");
  }
  return { ok: true, value: { kind, meta, payload: bytes.subarray(HEADER_LEN + m, total) } };
}

/** A `bytes` frame: its metadata and payload view. */
export function decodeBytes(input: ArrayBuffer | Uint8Array): Decoded<{ meta: BytesMeta; payload: Uint8Array }> {
  const f = decodeFrame(input);
  if (!f.ok) return f;
  if (f.value.kind !== FrameKind.bytes) return fail("expected a bytes frame");
  const m = f.value.meta as Partial<BytesMeta> | null;
  if (typeof m !== "object" || m === null || typeof m.mediaType !== "string") return fail("bad frame metadata");
  return { ok: true, value: { meta: m as BytesMeta, payload: f.value.payload } };
}

/** A file read for the code panel (#142). */
export interface FileFrame {
  meta: FileMeta;
  /**
   * The editor text: no byte-order mark, and `\n` endings for a file whose
   * endings are all `\r\n` or all `\r` (a mixed file keeps its `\r`).
   * `null` when `meta.hasText` is false (binary, or over 64 MB).
   * Repository text: insert as text, never as HTML.
   */
  text: string | null;
}

/** A `file` frame, its payload decoded as UTF-8. Never throws. */
export function decodeFile(input: ArrayBuffer | Uint8Array): Decoded<FileFrame> {
  const f = decodeFrame(input);
  if (!f.ok) return f;
  if (f.value.kind !== FrameKind.file) return fail("expected a file frame");
  const m = f.value.meta as Partial<FileMeta> | null;
  if (typeof m !== "object" || m === null || typeof m.node !== "string" || typeof m.diskHash !== "string" || typeof m.hasText !== "boolean") {
    return fail("bad frame metadata");
  }
  const text = m.hasText ? new TextDecoder("utf-8", { fatal: false }).decode(f.value.payload) : null;
  return { ok: true, value: { meta: m as FileMeta, text } };
}

const HEX: string[] = Array.from({ length: 256 }, (_, i) => i.toString(16).padStart(2, "0"));

function idHex(v: DataView, at: number): NodeId {
  // Little-endian u64: the high word is at +4. No BigInt, for speed.
  const hi = v.getUint32(at + 4, true);
  const lo = v.getUint32(at, true);
  return (HEX[hi >>> 24] + HEX[(hi >>> 16) & 255] + HEX[(hi >>> 8) & 255] + HEX[hi & 255] +
    HEX[lo >>> 24] + HEX[(lo >>> 16) & 255] + HEX[(lo >>> 8) & 255] + HEX[lo & 255]) as NodeId;
}

/** A `nodeList` frame as rows. Never throws. */
export function decodeNodeList(input: ArrayBuffer | Uint8Array): Decoded<NodeListFrame> {
  const f = decodeFrame(input);
  if (!f.ok) return f;
  if (f.value.kind !== FrameKind.nodeList) return fail("expected a nodeList frame");
  const mt = f.value.meta as Partial<NodeListMeta> | null;
  if (typeof mt !== "object" || mt === null || !Number.isInteger(mt.total) || typeof mt.valueUnit !== "string") {
    return fail("bad frame metadata");
  }
  const p = f.value.payload;
  if (p.length < 4) return fail("bad payload: no row count");
  const v = new DataView(p.buffer, p.byteOffset, p.byteLength);
  const n = v.getUint32(0, true);
  if (n * ROW_LEN + 4 > p.length) return fail("bad payload: rows exceed the payload");
  const text = new TextDecoder("utf-8", { fatal: true });
  const rows: NodeRow[] = new Array(n);
  let at = 4 + n * ROW_LEN;
  try {
    for (let i = 0; i < n; i++) {
      const r = 4 + i * ROW_LEN;
      const kind = NODE_KINDS[p[r + 8]];
      if (kind === undefined) return fail("bad payload: unknown node kind");
      if (at + 2 > p.length) return fail("bad payload: names exceed the payload");
      const len = v.getUint16(at, true);
      at += 2;
      if (at + len > p.length) return fail("bad payload: names exceed the payload");
      rows[i] = {
        id: idHex(v, r),
        kind,
        flags: p[r + 9],
        value: v.getFloat32(r + 12, true),
        name: text.decode(p.subarray(at, at + len)),
      };
      at += len;
    }
  } catch {
    return fail("bad payload: name is not UTF-8");
  }
  if (at !== p.length) return fail("bad payload: bytes after the last name");
  return { ok: true, value: { meta: f.value.meta as NodeListMeta, rows } };
}

export interface SpansFrame {
  meta: SpansMeta;
  /** Editor offsets (UTF-16 units) of each span's first unit. */
  starts: Uint32Array;
  /** Editor offsets just past each span's last unit. */
  ends: Uint32Array;
  /** Indexes into `meta.classNames`. */
  classes: Uint8Array;
}

/**
 * A `spans` frame as three typed arrays, no object per span. Rows are sorted
 * and do not overlap. Never throws.
 */
export function decodeSpans(input: ArrayBuffer | Uint8Array): Decoded<SpansFrame> {
  const f = decodeFrame(input);
  if (!f.ok) return f;
  if (f.value.kind !== FrameKind.spans) return fail("expected a spans frame");
  const m = f.value.meta as Partial<SpansMeta> | null;
  if (
    typeof m !== "object" || m === null || !Number.isInteger(m.count) ||
    (m.skipped !== null && typeof m.skipped !== "string") ||
    !Array.isArray(m.classNames) || !m.classNames.every((n) => typeof n === "string")
  ) {
    return fail("bad frame metadata");
  }
  const p = f.value.payload;
  const n = m.count as number;
  if (n < 0 || n * SPAN_LEN !== p.length) return fail("bad payload: length does not match the row count");
  const v = new DataView(p.buffer, p.byteOffset, p.byteLength);
  const starts = new Uint32Array(n);
  const ends = new Uint32Array(n);
  const classes = new Uint8Array(n);
  for (let i = 0; i < n; i++) {
    const at = i * SPAN_LEN;
    starts[i] = v.getUint32(at, true);
    ends[i] = v.getUint32(at + 4, true);
    classes[i] = p[at + 8];
  }
  return { ok: true, value: { meta: m as SpansMeta, starts, ends, classes } };
}

/** Builds a `spans` frame (tests and mocks). */
export function encodeSpans(meta: SpansMeta, starts: ArrayLike<number>, ends: ArrayLike<number>, classes: ArrayLike<number>): Uint8Array {
  const n = starts.length;
  const out = new Uint8Array(n * SPAN_LEN);
  const v = new DataView(out.buffer);
  for (let i = 0; i < n; i++) {
    v.setUint32(i * SPAN_LEN, starts[i], true);
    v.setUint32(i * SPAN_LEN + 4, ends[i], true);
    out[i * SPAN_LEN + 8] = classes[i];
  }
  return encodeFrame(FrameKind.spans, { count: n, skipped: meta.skipped ?? null, classNames: meta.classNames }, out);
}

/** Builds a frame. `meta` is written with `JSON.stringify`, so key order is the caller's. */
export function encodeFrame(kind: FrameKindValue, meta: unknown, payload: Uint8Array): Uint8Array {
  const m = new TextEncoder().encode(JSON.stringify(meta));
  const out = new Uint8Array(HEADER_LEN + m.length + payload.length);
  const v = new DataView(out.buffer);
  out.set(MAGIC, 0);
  v.setUint16(4, VERSION, true);
  v.setUint16(6, kind, true);
  v.setUint32(8, m.length, true);
  v.setUint32(12, payload.length, true);
  out.set(m, HEADER_LEN);
  out.set(payload, HEADER_LEN + m.length);
  return out;
}

/**
 * Builds a `nodeList` frame. Throws RangeError on a bad id, an unknown kind
 * or a name over 65,535 bytes (Rust cuts such a name instead; the page has
 * no reason to send one).
 */
export function encodeNodeList(meta: NodeListMeta, rows: readonly NodeRow[]): Uint8Array {
  const enc = new TextEncoder();
  const names = rows.map((r) => enc.encode(r.name));
  let size = 4 + rows.length * ROW_LEN;
  for (const nm of names) {
    if (nm.length > 0xffff) throw new RangeError("node name over 65535 bytes");
    size += 2 + nm.length;
  }
  const out = new Uint8Array(size);
  const v = new DataView(out.buffer);
  v.setUint32(0, rows.length, true);
  rows.forEach((r, i) => {
    const at = 4 + i * ROW_LEN;
    if (!/^[0-9a-f]{16}$/.test(r.id)) throw new RangeError("node id is not 16 lowercase hex digits");
    if (!NODE_KINDS.includes(r.kind)) throw new RangeError("unknown node kind");
    v.setUint32(at, parseInt(r.id.slice(8), 16), true);
    v.setUint32(at + 4, parseInt(r.id.slice(0, 8), 16), true);
    out[at + 8] = NODE_KINDS.indexOf(r.kind);
    out[at + 9] = r.flags;
    v.setFloat32(at + 12, r.value, true);
  });
  let at = 4 + rows.length * ROW_LEN;
  for (const nm of names) {
    v.setUint16(at, nm.length, true);
    out.set(nm, at + 2);
    at += 2 + nm.length;
  }
  return encodeFrame(FrameKind.nodeList, meta, out);
}

/** The city's outline for the minimap (#134): rows as parallel typed arrays. */
export type RectsMeta = Omit<MinimapMeta, "bounds"> & {
  /** West, south, east, north in world cells; the decoder checks they are finite. */
  bounds: [number, number, number, number];
};

export interface RectsFrame {
  meta: RectsMeta;
  /** South-west corner and size in cells, east and north of the bounds' south-west corner. */
  x: Float32Array;
  y: Float32Array;
  w: Float32Array;
  h: Float32Array;
  /** Plate colour index: `categoryColour(category)`. */
  category: Uint16Array;
  /** 0 for a region, 1 for a district. */
  kind: Uint8Array;
}

/** A `rects` frame. Never throws. */
export function decodeRects(input: ArrayBuffer | Uint8Array): Decoded<RectsFrame> {
  const f = decodeFrame(input);
  if (!f.ok) return f;
  if (f.value.kind !== FrameKind.rects) return fail("expected a rects frame");
  const m = f.value.meta as Partial<MinimapMeta> | null;
  if (
    typeof m !== "object" || m === null || !Number.isInteger(m.count) || !Number.isInteger(m.generation) ||
    !Array.isArray(m.bounds) || m.bounds.length !== 4 || !m.bounds.every((b) => typeof b === "number" && Number.isFinite(b)) ||
    typeof m.regions !== "boolean" || typeof m.simplified !== "boolean"
  ) {
    return fail("bad frame metadata");
  }
  const p = f.value.payload;
  const n = m.count as number;
  if (n < 0 || n * RECT_LEN !== p.length) return fail("bad payload: length does not match the row count");
  const v = new DataView(p.buffer, p.byteOffset, p.byteLength);
  const out: RectsFrame = {
    meta: m as RectsMeta,
    x: new Float32Array(n),
    y: new Float32Array(n),
    w: new Float32Array(n),
    h: new Float32Array(n),
    category: new Uint16Array(n),
    kind: new Uint8Array(n),
  };
  for (let i = 0; i < n; i++) {
    const at = i * RECT_LEN;
    out.x[i] = v.getFloat32(at, true);
    out.y[i] = v.getFloat32(at + 4, true);
    out.w[i] = v.getFloat32(at + 8, true);
    out.h[i] = v.getFloat32(at + 12, true);
    out.category[i] = v.getUint16(at + 16, true);
    out.kind[i] = p[at + 18];
  }
  return { ok: true, value: out };
}

/** Builds a `rects` frame (tests and mocks); `count` is set from the rows. */
export function encodeRects(meta: Omit<RectsMeta, "count">, rows: readonly (readonly number[])[]): Uint8Array {
  const out = new Uint8Array(rows.length * RECT_LEN);
  const v = new DataView(out.buffer);
  rows.forEach((r, i) => {
    const at = i * RECT_LEN;
    for (let k = 0; k < 4; k++) v.setFloat32(at + 4 * k, r[k], true);
    v.setUint16(at + 16, r[4], true);
    out[at + 18] = r[5];
  });
  const { bounds, generation, regions, simplified } = meta;
  return encodeFrame(FrameKind.rects, { bounds, count: rows.length, generation, regions, simplified }, out);
}

// In the order of atlas_core::EdgeKind's and Confidence's numbers.
const EDGE_KINDS: readonly EdgeKind[] = [
  "imports",
  "calls",
  "usesType",
  "inherits",
  "reads",
  "writes",
  "sends",
  "receives",
  "loads",
  "configuredBy",
  "tests",
  "generates",
  "changesWith",
];
const CONFIDENCES: readonly Confidence[] = ["possible", "likely", "resolved", "exact"];
const DIRECTIONS: readonly (Direction | null)[] = [null, "out", "in"];
const LEVELS: readonly (UnusedLevel | null)[] = [null, "possiblyUnused", "unused"];

/**
 * One row of a `links` frame (#423). What each field means depends on the
 * query (`meta.summary.query`); the table is in crates/atlas-api/src/links.rs.
 * Unused fields are zero or `null`.
 */
export interface LinkRow {
  id: NodeId;
  kind: NodeKind;
  direction: Direction | null;
  edgeKind: EdgeKind | null;
  confidence: Confidence | null;
  /** Blast radius layer (1 is a direct dependant). */
  depth: number;
  level: UnusedLevel | null;
  /** References, a file's lines, a hub's dependants, a path's step or a place on a cycle's loop. */
  count: number;
  /** A path's or a cycle's number. */
  group: number;
  /** A site's line, or a symbol's first line (1-based; 0 when unused). */
  line: number;
  /** Repository text: insert as text, never as HTML. */
  name: string;
  /** Repository-relative path (a symbol's file); empty when none. */
  path: string;
}

export interface LinksFrame {
  meta: LinksMeta;
  rows: LinkRow[];
}

/** A `links` frame as rows. Never throws. */
export function decodeLinks(input: ArrayBuffer | Uint8Array): Decoded<LinksFrame> {
  const f = decodeFrame(input);
  if (!f.ok) return f;
  if (f.value.kind !== FrameKind.links) return fail("expected a links frame");
  const mt = f.value.meta as Partial<LinksMeta> | null;
  if (
    typeof mt !== "object" || mt === null || !Number.isInteger(mt.total) || typeof mt.grain !== "string" ||
    typeof mt.includePossible !== "boolean" || typeof mt.summary !== "object" || mt.summary === null ||
    typeof (mt.summary as { query?: unknown }).query !== "string"
  ) {
    return fail("bad frame metadata");
  }
  const p = f.value.payload;
  if (p.length < 4) return fail("bad payload: no row count");
  const v = new DataView(p.buffer, p.byteOffset, p.byteLength);
  const n = v.getUint32(0, true);
  if (n * LINK_ROW_LEN + 4 > p.length) return fail("bad payload: rows exceed the payload");
  const text = new TextDecoder("utf-8", { fatal: true });
  let at = 4 + n * LINK_ROW_LEN;
  const string = (): string | undefined => {
    if (at + 2 > p.length) return undefined;
    const len = v.getUint16(at, true);
    at += 2;
    if (at + len > p.length) return undefined;
    const s = text.decode(p.subarray(at, at + len));
    at += len;
    return s;
  };
  const rows: LinkRow[] = new Array(n);
  try {
    for (let i = 0; i < n; i++) {
      const r = 4 + i * LINK_ROW_LEN;
      const kind = NODE_KINDS[p[r + 8]];
      const direction = DIRECTIONS[p[r + 9]];
      const edgeKind = p[r + 10] === 0 ? null : EDGE_KINDS[p[r + 10] - 1];
      const confidence = p[r + 11] === 0 ? null : CONFIDENCES[p[r + 11] - 1];
      const level = LEVELS[p[r + 13]];
      if (kind === undefined) return fail("bad payload: unknown node kind");
      if (direction === undefined) return fail("bad payload: unknown direction");
      if (edgeKind === undefined) return fail("bad payload: unknown edge kind");
      if (confidence === undefined) return fail("bad payload: unknown confidence");
      if (level === undefined) return fail("bad payload: unknown unused level");
      const name = string();
      const path = name === undefined ? undefined : string();
      if (name === undefined || path === undefined) return fail("bad payload: names exceed the payload");
      rows[i] = {
        id: idHex(v, r),
        kind,
        direction,
        edgeKind,
        confidence,
        depth: p[r + 12],
        level,
        count: v.getUint32(r + 16, true),
        group: v.getUint32(r + 20, true),
        line: v.getUint32(r + 24, true),
        name,
        path,
      };
    }
  } catch {
    return fail("bad payload: name is not UTF-8");
  }
  if (at !== p.length) return fail("bad payload: bytes after the last name");
  return { ok: true, value: { meta: mt as LinksMeta, rows } };
}

/**
 * Builds a `links` frame (tests and mocks). Throws RangeError on a bad id, an
 * unknown kind, a number out of its field's range or a name or path over
 * 65,535 bytes.
 */
export function encodeLinks(meta: LinksMeta, rows: readonly LinkRow[]): Uint8Array {
  const enc = new TextEncoder();
  const strings = rows.map((r) => [enc.encode(r.name), enc.encode(r.path)]);
  let size = 4 + rows.length * LINK_ROW_LEN;
  for (const pair of strings) {
    for (const s of pair) {
      if (s.length > 0xffff) throw new RangeError("name or path over 65535 bytes");
      size += 2 + s.length;
    }
  }
  const out = new Uint8Array(size);
  const v = new DataView(out.buffer);
  v.setUint32(0, rows.length, true);
  const index = <T>(list: readonly T[], value: T, what: string) => {
    const i = list.indexOf(value);
    if (i < 0) throw new RangeError(`unknown ${what}`);
    return i;
  };
  rows.forEach((r, i) => {
    const at = 4 + i * LINK_ROW_LEN;
    if (!/^[0-9a-f]{16}$/.test(r.id)) throw new RangeError("node id is not 16 lowercase hex digits");
    const whole = (x: number, max: number) => Number.isInteger(x) && x >= 0 && x <= max;
    if (!whole(r.depth, 0xff)) throw new RangeError("depth is not a byte");
    if (!whole(r.count, 0xffffffff) || !whole(r.group, 0xffffffff) || !whole(r.line, 0xffffffff)) {
      throw new RangeError("count, group or line is not a u32");
    }
    v.setUint32(at, parseInt(r.id.slice(8), 16), true);
    v.setUint32(at + 4, parseInt(r.id.slice(0, 8), 16), true);
    out[at + 8] = index(NODE_KINDS, r.kind, "node kind");
    out[at + 9] = index(DIRECTIONS, r.direction, "direction");
    out[at + 10] = r.edgeKind === null ? 0 : index(EDGE_KINDS, r.edgeKind, "edge kind") + 1;
    out[at + 11] = r.confidence === null ? 0 : index(CONFIDENCES, r.confidence, "confidence") + 1;
    out[at + 12] = r.depth;
    out[at + 13] = index(LEVELS, r.level, "unused level");
    v.setUint32(at + 16, r.count, true);
    v.setUint32(at + 20, r.group, true);
    v.setUint32(at + 24, r.line, true);
  });
  let at = 4 + rows.length * LINK_ROW_LEN;
  for (const pair of strings) {
    for (const s of pair) {
      v.setUint16(at, s.length, true);
      out.set(s, at + 2);
      at += 2 + s.length;
    }
  }
  return encodeFrame(FrameKind.links, meta, out);
}
