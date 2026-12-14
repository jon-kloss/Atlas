// Pure maths of the minimap's highlight marks (#348, usability ideas 5.3).
// A lit building is a small square in the accent colour, never smaller than
// `MIN_MARK_PX` so a one-cell building shows; above 2,000 lit files Rust
// sends one row per district instead, tinted by the lit share.
// No dependencies and no non-erasable TypeScript: Node's test runner loads it.

import { worldToMini, type Bounds, type Fit } from "./geometry.ts";

/** Row kinds in the marks frame. */
export const MARK_BUILDING = 2;
export const MARK_DISTRICT = 3;

/** The smallest side of a building's mark, CSS pixels. */
export const MIN_MARK_PX = 2;

/** Alpha of the city's district fills: plain, and dimmed while a set is lit. */
export const CITY_ALPHA = 0.7;
export const CITY_ALPHA_DIMMED = 0.25;

/** A district tint's alpha at no share and at a full one. */
export const TINT_MIN = 0.2;
export const TINT_MAX = 0.85;

/** Pixel rectangle: left, top, width, height in CSS pixels. */
export type PxRect = [number, number, number, number];

/**
 * The pixel rectangle of a row (x, y, w, h in cells, relative to the
 * bounds' south-west corner). A side under `min` pixels grows to `min`
 * about the row's centre.
 */
export function rowToPx(
  fit: Fit,
  bounds: Bounds,
  x: number,
  y: number,
  w: number,
  h: number,
  min = 0,
): PxRect {
  const [west, south] = bounds;
  // North-west corner: the minimap is north up.
  const [px, py] = worldToMini(fit, [west + x, south + y + h]);
  const pw = w * fit.scale;
  const ph = h * fit.scale;
  const sw = Math.max(min, pw);
  const sh = Math.max(min, ph);
  return [px + (pw - sw) / 2, py + (ph - sh) / 2, sw, sh];
}

/** A district tint's alpha for a lit share in thousandths (0..1000; more is clamped). */
export function tintAlpha(thousandths: number): number {
  const share = Math.min(1, Math.max(0, (Number.isFinite(thousandths) ? thousandths : 0) / 1000));
  return TINT_MIN + (TINT_MAX - TINT_MIN) * share;
}

/** The city fills' alpha: dimmed while a set is lit, so the marks stand out. */
export function cityAlpha(lit: boolean): number {
  return lit ? CITY_ALPHA_DIMMED : CITY_ALPHA;
}
