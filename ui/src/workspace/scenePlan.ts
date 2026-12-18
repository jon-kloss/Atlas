import type { Block, City, Plot } from "./geometry";

export const MAX_BUILDINGS = 4000;
export const MAX_LABELS = 60;
export const MAX_RIBBONS = 150;

export type Point = { x: number; z: number };
type View = Point & { zoom: number; yaw: number; pitch: number };
export type MapView = View & { anchor?: string; origin?: Point };
export type LabelMode = "Auto" | "Files" | "Folders" | "Off";
export type Display = {
  selection?: string;
  flat: boolean;
  labels: LabelMode;
  metrics?: Map<string, { height: number; color: string }>;
  preview?: string;
  incoming?: Set<string>;
  outgoing?: Set<string>;
  route: string[];
  lit: Set<string>;
};

// Store the absolute target too. Removing the anchor should never discard
// the target, zoom, or orientation.
export function restoreView(city: City, saved: MapView): View {
  const { anchor, origin, zoom, yaw, pitch, x, z } = saved;
  const block = anchor && city.byId.get(anchor);
  return block && origin
    ? { x: x + (block.x - origin.x), z: z + (block.z - origin.z), zoom, yaw, pitch }
    : { x, z, zoom, yaw, pitch };
}

export function heightOf(b: Block, display: Display) {
  return display.flat ? 0.05 : Math.max(0.05, display.metrics?.get(b.id)?.height ?? b.height);
}

export interface Tile extends Point {
  width: number;
  depth: number;
  count: number;
  plot?: Plot;
  children?: Tile[];
  // The tallest building at the highest highlight priority lends the
  // aggregate its colour. The tallest overall sets its silhouette.
  sample: Block;
  priority: number;
  height: number;
}

// Build a sparse quadtree once per index, using integer file slots.
// Bounding rectangles are tight even at the ragged edges of a plot.
export function tileTree(city: City): Tile | undefined {
  let level: Tile[] = [];
  for (const plot of city.plots) {
    for (const b of plot.files) {
      level.push({
        x: b.x, z: b.z, width: 0.88, depth: 0.88, sample: b,
        height: b.height, count: 1, priority: 0, plot,
      });
    }
  }
  for (let size = 2; level.length > 1; size *= 2) {
    const groups = new Map<string, Tile[]>();
    for (const t of level) {
      const key = Math.floor(t.x / size) + "/" + Math.floor(t.z / size);
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key)!.push(t);
    }
    level = [];
    for (const children of groups.values()) {
      const first = children[0];
      if (children.length === 1) {
        level.push(first);
        continue;
      }
      const left = Math.min(...children.map((t) => t.x - t.width / 2));
      const right = Math.max(...children.map((t) => t.x + t.width / 2));
      const top = Math.min(...children.map((t) => t.z - t.depth / 2));
      const bottom = Math.max(...children.map((t) => t.z + t.depth / 2));
      level.push({
        x: (left + right) / 2, z: (top + bottom) / 2,
        width: right - left, depth: bottom - top, children,
        plot: children.every((t) => t.plot === first.plot) ? first.plot : undefined,
        count: children.reduce((n, t) => n + t.count, 0),
        height: Math.max(...children.map((t) => t.height)),
        sample: first.sample, priority: 0,
      });
    }
  }
  return level[0];
}

export function styleTree(t: Tile, display: Display, route: Set<string>) {
  if (!t.children) {
    const id = t.sample.id;
    t.height = heightOf(t.sample, display);
    t.priority = id === display.selection ? 5 : id === display.preview ? 4 :
      display.lit.has(id) || route.has(id) ? 3 :
      display.incoming?.has(id) ? 2 : display.outgoing?.has(id) ? 1 : 0;
    return;
  }
  let best = t.children[0];
  t.height = 0;
  for (const child of t.children) {
    styleTree(child, display, route);
    t.height = Math.max(t.height, child.height);
    if (child.priority > best.priority || (child.priority === best.priority && child.height > best.height))
      best = child;
  }
  t.sample = best.sample;
  t.priority = best.priority;
}

// Orthographic projection of each box onto the two viewport axes. Include
// walls crossing the viewport even when their roof centres are off screen.
export function viewport(target: Point, pitch: number, yaw: number, width: number, height: number) {
  const c = Math.cos(yaw), s = Math.sin(yaw), tilt = Math.sin(pitch), up = Math.cos(pitch);
  const ac = Math.abs(c), as = Math.abs(s);
  return (t: Tile) => {
    const dx = t.x - target.x, dz = t.z - target.z;
    return Math.abs(dx * c - dz * s) * 2 <= width + ac * t.width + as * t.depth &&
      Math.abs((dx * s + dz * c) * tilt * 2 - t.height * up) <=
        height + (as * t.width + ac * t.depth) * tilt + t.height * up;
  };
}

type Visible = (t: Tile) => boolean;

// Refine breadth first. Keep a parent in place when splitting it would
// exceed the budget, so no branch is silently truncated at the limit.
export function frameTiles(root: Tile, visible: Visible, unit: number) {
  const queue = visible(root) ? [root] : [];
  const drawn: Tile[] = [];
  for (let i = 0; i < queue.length; i++) {
    const t = queue[i];
    if (t.children && Math.max(t.width, t.depth) * unit > 12) {
      const parts = t.children.filter(visible);
      if (drawn.length + queue.length - i - 1 + parts.length <= MAX_BUILDINGS) {
        queue.push(...parts);
        continue;
      }
    }
    drawn.push(t);
  }
  return drawn;
}

export function visibleIds(root: Tile, visible: Visible) {
  const ids = new Set<string>();
  function visit(t: Tile) {
    if (!visible(t)) return;
    if (t.children) t.children.forEach(visit);
    else ids.add(t.sample.id);
  }
  visit(root);
  return ids;
}

export type Ribbon = { from: Block; to: Block; kind: "route" | "incoming" | "outgoing" };
export function ribbons(city: City, options: Display) {
  const lines: Ribbon[] = [];
  function add(a: string, b: string, kind: Ribbon["kind"]) {
    const from = city.byId.get(a), to = city.byId.get(b);
    if (from && to && from !== to) lines.push({ from, to, kind });
  }
  for (let i = 1; i < options.route.length && lines.length < MAX_RIBBONS; i++)
    add(options.route[i - 1], options.route[i], "route");
  const id = options.selection;
  if (!id) return lines;
  const incoming = options.incoming?.values(), outgoing = options.outgoing?.values();
  while (lines.length < MAX_RIBBONS) {
    const source = incoming?.next().value, target = outgoing?.next().value;
    if (!source && !target) break;
    if (source) add(source, id, "incoming");
    if (target && lines.length < MAX_RIBBONS) add(id, target, "outgoing");
  }
  return lines;
}

export type Projected = { x: number; y: number; tile: Tile };
export function nearest(items: Projected[], origin: { x: number; y: number }, dx = 0, dy = 0) {
  let best: Tile | undefined;
  let score = Infinity;
  for (const item of items) {
    const x = item.x - origin.x, y = item.y - origin.y;
    if ((dx || dy) && x * dx + y * dy <= 0) continue;
    const distance = x * x + y * y + 4 * (x * dy - y * dx) ** 2;
    if (distance < score) {
      score = distance;
      best = item.tile;
    }
  }
  return best;
}
