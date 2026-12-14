// The mock's highlight set (#348): which of the scenario's files a request
// lights, the legend's counts, and the minimap marks. Plain functions; the
// backend (index.ts) keeps the state and publishes `highlightChanged`.

import type { Highlight, NodeId, NodeRef } from "../bindings.ts";
import type { RectsFrame } from "../frame.ts";
import { MOCK_BOUNDS, mockRects } from "./minimap.ts";

/** Above this many lit files the marks are one tint per district, as in Rust. */
export const MARKS_SIMPLIFY_ABOVE = 2000;

/** Side of a lit building's square in the mock city, cells. */
export const MARK_SIZE = 6;

/**
 * The mock district (minimap row) each file of `nodes` stands in: the n-th
 * file goes to row n modulo `units`. Empty when there are no rows.
 */
export function mockDistricts(nodes: readonly NodeRef[], units: number): Map<NodeId, number> {
  const n = Math.max(0, Math.floor(units));
  const out = new Map<NodeId, number>();
  if (n === 0) return out;
  nodes.filter((node) => node.kind === "file").forEach((node, i) => out.set(node.id, i % n));
  return out;
}

/** What a request lights: its known files once each, in request order, and the counts. */
export interface MockLit {
  files: NodeId[];
  highlight: Highlight;
}

export function mockLight(
  label: string,
  ids: readonly NodeId[],
  nodes: readonly NodeRef[],
  units: number,
  generation: number,
): MockLit {
  const districtOf = mockDistricts(nodes, units);
  const files: NodeId[] = [];
  let notOnMap = 0;
  for (const id of new Set(ids)) {
    if (districtOf.has(id)) files.push(id);
    else notOnMap += 1;
  }
  const districts = new Set(files.map((id) => districtOf.get(id))).size;
  return { files, highlight: { label, lit: files.length, districts, notOnMap, generation } };
}

/**
 * The marks frame for `files`: a kind-2 square per file inside its
 * district's rectangle, or, above `MARKS_SIMPLIFY_ABOVE`, a kind-3 row per
 * district with its lit share in thousandths as `category`.
 */
export function mockMarks(
  files: readonly NodeId[],
  nodes: readonly NodeRef[],
  units: number,
  generation: number,
  simplifyAbove = MARKS_SIMPLIFY_ABOVE,
): RectsFrame {
  const city = mockRects(units, 0);
  const districtOf = mockDistricts(nodes, units);
  const rows: [number, number, number, number, number, number][] = [];
  if (files.length > simplifyAbove) {
    const total = new Map<number, number>();
    for (const d of districtOf.values()) total.set(d, (total.get(d) ?? 0) + 1);
    const lit = new Map<number, number>();
    for (const id of files) {
      const d = districtOf.get(id);
      if (d !== undefined) lit.set(d, (lit.get(d) ?? 0) + 1);
    }
    for (const [d, n] of [...lit].sort((a, b) => a[0] - b[0])) {
      const share = Math.round((1000 * n) / (total.get(d) ?? n));
      rows.push([city.x[d], city.y[d], city.w[d], city.h[d], Math.min(1000, share), 3]);
    }
  } else {
    const placed = new Map<number, number>();
    for (const id of files) {
      const d = districtOf.get(id);
      if (d === undefined) continue;
      const j = placed.get(d) ?? 0;
      placed.set(d, j + 1);
      // Spread over the inner 80% of the district by a low-discrepancy
      // sequence: deterministic, and no two files share a spot.
      const fx = ((j + 1) * 0.618034) % 1;
      const fy = ((j + 1) * 0.754878) % 1;
      const x = city.x[d] + 0.1 * city.w[d] + fx * (0.8 * city.w[d] - MARK_SIZE);
      const y = city.y[d] + 0.1 * city.h[d] + fy * (0.8 * city.h[d] - MARK_SIZE);
      rows.push([x, y, MARK_SIZE, MARK_SIZE, 0, 2]);
    }
  }
  const n = rows.length;
  const out: RectsFrame = {
    meta: { bounds: [...MOCK_BOUNDS], count: n, generation, regions: city.meta.regions, simplified: files.length > simplifyAbove },
    x: new Float32Array(n),
    y: new Float32Array(n),
    w: new Float32Array(n),
    h: new Float32Array(n),
    category: new Uint16Array(n),
    kind: new Uint8Array(n),
  };
  rows.forEach(([x, y, w, h, c, k], i) => {
    out.x[i] = x;
    out.y[i] = y;
    out.w[i] = w;
    out.h[i] = h;
    out.category[i] = c;
    out.kind[i] = k;
  });
  return out;
}
