// The mock city's outline for the minimap (#134): `units` rectangles in a
// grid over a fixed 900 by 600 cell city centred on the origin. As Rust does,
// more than 24 units are shown as regions.

import type { RectsFrame } from "../frame.ts";

/** The most units shown as districts; above it, regions (SDD 4.1). */
export const REGION_THRESHOLD = 24;

/** The city's bounds in world cells: west, south, east, north. */
export const MOCK_BOUNDS: [number, number, number, number] = [-450, -300, 450, 300];

export function mockRects(units: number, generation: number): RectsFrame {
  const n = Math.max(0, Math.floor(units));
  const regions = n > REGION_THRESHOLD;
  const [w0, s0, e0, n0] = MOCK_BOUNDS;
  const width = e0 - w0;
  const height = n0 - s0;
  const cols = Math.max(1, Math.ceil(Math.sqrt((n * width) / height)));
  const rows = Math.max(1, Math.ceil(n / cols));
  const cw = width / cols;
  const ch = height / rows;
  const out: RectsFrame = {
    meta: { bounds: [...MOCK_BOUNDS], count: n, generation, regions, simplified: false },
    x: new Float32Array(n),
    y: new Float32Array(n),
    w: new Float32Array(n),
    h: new Float32Array(n),
    category: new Uint16Array(n),
    kind: new Uint8Array(n),
  };
  for (let i = 0; i < n; i++) {
    out.x[i] = (i % cols) * cw + 1;
    out.y[i] = height - (Math.floor(i / cols) + 1) * ch + 1;
    out.w[i] = cw - 2;
    out.h[i] = ch - 2;
    out.category[i] = i;
    out.kind[i] = regions ? 0 : 1;
  }
  return out;
}
