// Pure geometry of the minimap (#134). World coordinates are cells, x east
// and y north; the minimap is north up, so a pixel's y grows southward.
// No dependencies and no non-erasable TypeScript: Node's test runner loads it.

export type Vec = readonly [number, number];
/** West, south, east, north in world cells (`MinimapMeta.bounds`). */
export type Bounds = readonly [number, number, number, number];

/** How a city fits a canvas: pixel = origin + scale * (world x, -world y). */
export interface Fit {
  scale: number;
  /** Pixel position of the world point (0, 0). */
  ox: number;
  oy: number;
}

/**
 * The transform that fits `bounds` into a canvas of `width` by `height` CSS
 * pixels, centred, with `pad` pixels around. A city with no extent gets
 * scale 1 at the centre, so nothing divides by zero.
 */
export function fitTransform(bounds: Bounds, width: number, height: number, pad = 4): Fit {
  const [w, s, e, n] = bounds;
  const bw = e - w;
  const bh = n - s;
  const aw = Math.max(1, width - 2 * pad);
  const ah = Math.max(1, height - 2 * pad);
  const scale = bw > 0 && bh > 0 ? Math.min(aw / bw, ah / bh) : 1;
  const cx = (w + e) / 2;
  const cy = (s + n) / 2;
  return { scale, ox: width / 2 - cx * scale, oy: height / 2 + cy * scale };
}

export function worldToMini(fit: Fit, [x, y]: Vec): [number, number] {
  return [fit.ox + x * fit.scale, fit.oy - y * fit.scale];
}

export function miniToWorld(fit: Fit, [px, py]: Vec): [number, number] {
  return [(px - fit.ox) / fit.scale, (fit.oy - py) / fit.scale];
}

/** `bounds` grown by `margin` cells on every side. */
export function grow(bounds: Bounds, margin: number): Bounds {
  return [bounds[0] - margin, bounds[1] - margin, bounds[2] + margin, bounds[3] + margin];
}

type Edge = (p: Vec) => number; // > 0 inside

/**
 * The view frame (the ground under the screen corners) cut to `bounds` grown
 * by `margin`: a tilted camera can see to the horizon, and the part far
 * outside the city is not worth drawing. Sutherland-Hodgman; the polygon may
 * gain corners and is empty when the view is wholly outside.
 */
export function clipFrame(frame: readonly Vec[], bounds: Bounds, margin: number): Vec[] {
  const [w, s, e, n] = grow(bounds, margin);
  const edges: Edge[] = [(p) => p[0] - w, (p) => e - p[0], (p) => p[1] - s, (p) => n - p[1]];
  let poly: Vec[] = frame.filter((p) => Number.isFinite(p[0]) && Number.isFinite(p[1]));
  if (poly.length !== frame.length) return [];
  for (const inside of edges) {
    const input = poly;
    poly = [];
    for (let i = 0; i < input.length; i++) {
      const a = input[i];
      const b = input[(i + 1) % input.length];
      const da = inside(a);
      const db = inside(b);
      if (da >= 0) poly.push(a);
      if ((da >= 0) !== (db >= 0)) {
        const t = da / (da - db);
        poly.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
      }
    }
    if (poly.length === 0) return [];
  }
  return poly;
}

/** Whether `p` is inside the polygon (even-odd rule). */
export function inPolygon(poly: readonly Vec[], [x, y]: Vec): boolean {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i];
    const [xj, yj] = poly[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
  }
  return inside;
}

/** `p` moved into `bounds`. */
export function clampTo(bounds: Bounds, [x, y]: Vec): [number, number] {
  return [Math.min(bounds[2], Math.max(bounds[0], x)), Math.min(bounds[3], Math.max(bounds[1], y))];
}

/**
 * Where the view centre goes when the pointer is at `pointer` (world cells)
 * in a drag that grabbed the view at `grab`, an offset from the centre: the
 * frame follows the pointer without jumping. A press outside the frame has
 * a zero grab, so the centre goes to the pointer. The result stays in
 * `bounds`.
 */
export function dragCentre(bounds: Bounds, pointer: Vec, grab: Vec): [number, number] {
  return clampTo(bounds, [pointer[0] - grab[0], pointer[1] - grab[1]]);
}

/** One arrow-key step: a twentieth of the larger side of the city. */
export function nudgeStep(bounds: Bounds): number {
  return Math.max(1, Math.max(bounds[2] - bounds[0], bounds[3] - bounds[1]) / 20);
}

export type Arrow = "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown";

/** The centre after an arrow key: north up, so up is north. Held in `bounds`. */
export function nudge(bounds: Bounds, centre: Vec, key: Arrow, big = false): [number, number] {
  const step = nudgeStep(bounds) * (big ? 4 : 1);
  const dx = key === "ArrowLeft" ? -step : key === "ArrowRight" ? step : 0;
  const dy = key === "ArrowUp" ? step : key === "ArrowDown" ? -step : 0;
  return clampTo(bounds, [centre[0] + dx, centre[1] + dy]);
}

/**
 * Rotation of the compass needle in radians, clockwise, for a camera
 * `heading` (radians clockwise from north). The camera looks along the
 * heading, so north is the same angle counter-clockwise from the screen's up.
 */
export function needleAngle(heading: number | null): number {
  return heading !== null && Number.isFinite(heading) ? 0 - heading : 0;
}

/** Compass bearing as a whole number of degrees in 0 to 359, for the label. */
export function headingDegrees(heading: number | null): number {
  if (heading === null || !Number.isFinite(heading)) return 0;
  const d = Math.round((heading * 180) / Math.PI) % 360;
  return d < 0 ? d + 360 : d;
}

/** Whether the camera is at north, within half a degree. */
export function atNorth(heading: number | null): boolean {
  if (heading === null || !Number.isFinite(heading)) return true;
  return Math.abs(Math.sin(heading / 2)) < Math.sin((0.5 * Math.PI) / 360);
}

/**
 * Runs `send` at most once per animation frame with the latest value, and
 * always delivers the last one. `schedule` is `requestAnimationFrame` in the
 * page and a test stub elsewhere.
 */
export function perFrame<T>(
  send: (value: T) => void,
  schedule: (run: () => void) => void,
): (value: T) => void {
  let pending: { value: T } | null = null;
  return (value) => {
    const queued = pending !== null;
    pending = { value };
    if (queued) return;
    schedule(() => {
      const p = pending;
      pending = null;
      if (p) send(p.value);
    });
  };
}
