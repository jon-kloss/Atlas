// Draws the minimap's two layers (#134). The city's rectangles, and the
// highlight marks over them (#348), go to an offscreen canvas that changes
// only when the layout, the marks, the theme or the size does; the view frame is drawn over a copy of it on every camera event.
// Canvas drawing is not asserted in tests; the geometry is (geometry.ts).

import type { RectsFrame } from "../../api/frame.ts";
import { categoryColour } from "../../theme.ts";
import { worldToMini, type Fit, type Vec } from "./geometry.ts";
import { MARK_BUILDING, MARK_DISTRICT, MIN_MARK_PX, cityAlpha, rowToPx, tintAlpha } from "./marks.ts";

/** The colours the canvas needs, resolved from the theme's tokens. */
export interface Palette {
  categories: string[];
  edge: string;
  accent: string;
  accentFill: string;
}

/**
 * A canvas cannot read CSS variables, so each token is resolved through a
 * probe element's computed colour. Call once per theme change.
 */
export function resolvePalette(host: HTMLElement, categories: number): Palette {
  const probe = document.createElement("span");
  probe.style.display = "none";
  host.appendChild(probe);
  const resolve = (css: string) => {
    probe.style.color = "";
    probe.style.color = css;
    return getComputedStyle(probe).color;
  };
  const palette: Palette = {
    categories: Array.from({ length: categories }, (_, i) => resolve(categoryColour(i).colour)),
    edge: resolve("color-mix(in srgb, var(--text) 35%, transparent)"),
    accent: resolve("var(--accent)"),
    accentFill: resolve("color-mix(in srgb, var(--accent) 22%, transparent)"),
  };
  probe.remove();
  return palette;
}

/** How many distinct category colours the palette resolves before it repeats. */
export const PALETTE_SIZE = 16;

/**
 * The city's rectangles, drawn once. `fit` maps world cells to CSS pixels.
 * `lit`: a highlight set is shown, so the fills are dimmed.
 */
export function drawCity(
  ctx: CanvasRenderingContext2D,
  rects: RectsFrame,
  fit: Fit,
  palette: Palette,
  dpr: number,
  width: number,
  height: number,
  lit = false,
): void {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, width, height);
  const [west, south] = rects.meta.bounds;
  ctx.lineWidth = 1;
  ctx.strokeStyle = palette.edge;
  ctx.globalAlpha = 1;
  for (let i = 0; i < rects.x.length; i++) {
    // Rows are relative to the bounds' south-west corner.
    const x0 = west + rects.x[i];
    const y1 = south + rects.y[i] + rects.h[i];
    const [px, py] = worldToMini(fit, [x0, y1]);
    const w = Math.max(1, rects.w[i] * fit.scale);
    const h = Math.max(1, rects.h[i] * fit.scale);
    ctx.globalAlpha = cityAlpha(lit);
    ctx.fillStyle = palette.categories[rects.category[i] % palette.categories.length] ?? palette.edge;
    ctx.fillRect(px, py, w, h);
    ctx.globalAlpha = 1;
    ctx.strokeRect(px + 0.5, py + 0.5, Math.max(0, w - 1), Math.max(0, h - 1));
  }
}

/**
 * The highlight marks over the city (#348): a square in the accent colour
 * per lit building, at least `MIN_MARK_PX` on a side, and a tint per
 * district whose alpha follows its lit share. Call after `drawCity`.
 */
export function drawMarks(ctx: CanvasRenderingContext2D, marks: RectsFrame, fit: Fit, palette: Palette, dpr: number): void {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const bounds = marks.meta.bounds;
  ctx.fillStyle = palette.accent;
  for (let i = 0; i < marks.x.length; i++) {
    const kind = marks.kind[i];
    if (kind !== MARK_BUILDING && kind !== MARK_DISTRICT) continue;
    const building = kind === MARK_BUILDING;
    const [x, y, w, h] = rowToPx(fit, bounds, marks.x[i], marks.y[i], marks.w[i], marks.h[i], building ? MIN_MARK_PX : 1);
    ctx.globalAlpha = building ? 1 : tintAlpha(marks.category[i]);
    ctx.fillRect(x, y, w, h);
  }
  ctx.globalAlpha = 1;
}

/** The view frame over the city: a polygon, or a dot when the view has no extent. */
export function drawView(
  ctx: CanvasRenderingContext2D,
  poly: readonly Vec[],
  centre: Vec,
  fit: Fit,
  palette: Palette,
  dpr: number,
): void {
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const pts = poly.map((p) => worldToMini(fit, p));
  if (pts.length >= 3) {
    ctx.beginPath();
    pts.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y)));
    ctx.closePath();
    ctx.fillStyle = palette.accentFill;
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.lineJoin = "round";
    ctx.strokeStyle = palette.accent;
    ctx.stroke();
  }
  const [cx, cy] = worldToMini(fit, centre);
  ctx.beginPath();
  ctx.arc(cx, cy, 2.5, 0, Math.PI * 2);
  ctx.fillStyle = palette.accent;
  ctx.fill();
}
