import type { Confidence } from "../api/bindings.ts";
import type { Block, City, Plot } from "./geometry";
import type { BlockMetric } from "./metrics";
import { strength } from "./relationships.ts";

export const MAX_BUILDINGS = 4000;
export const MAX_LABELS = 60;
export const MAX_RIBBONS = 150;
export const PRIORITY = { normal: 0, outgoing: 1, incoming: 2, lit: 3, preview: 4, selection: 5 } as const;

export type Point = { x: number; z: number };
type View = Point & { zoom: number; yaw: number; pitch: number };
export type MapView = View & { anchor?: string; origin?: Point };
export type LabelMode = "Auto" | "Files" | "Folders" | "Off";
export type Display = {
  /** No set means no filter. An empty set intentionally hides every block. */
  matched?: ReadonlySet<string>;
  selection?: string;
  flat: boolean;
  labels: LabelMode;
  metrics?: Map<string, BlockMetric>;
  preview?: string;
  incoming?: Set<string>;
  outgoing?: Set<string>;
  incomingConfidence?: ReadonlyMap<string, Confidence>;
  outgoingConfidence?: ReadonlyMap<string, Confidence>;
  route: string[];
  // The step arriving at stop i carries the edge confidence.
  routeConfidence?: readonly (Confidence | null | undefined)[];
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

export function metricHeight(b: Block, display: Display) {
  return Math.max(0.05, display.metrics?.get(b.id)?.height ?? b.height);
}

export function heightOf(b: Block, display: Display) {
  return display.flat ? 0.05 : metricHeight(b, display);
}

export interface Tile extends Point {
  width: number;
  depth: number;
  count: number;
  plot?: Plot;
  children?: Tile[];
  hasLandmark?: boolean;
  hasHub?: boolean;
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
        height: b.height, count: 1, priority: PRIORITY.normal, plot,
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
        sample: first.sample, priority: PRIORITY.normal,
      });
    }
  }
  return level[0];
}

export function styleTree(t: Tile, display: Display, route: Set<string>) {
  if (!t.children) {
    const id = t.sample.id;
    t.count = !display.matched || display.matched.has(id) ? 1 : 0;
    if (!t.count) {
      t.hasLandmark = t.hasHub = false;
      return;
    }
    const metric = display.metrics?.get(id);
    t.hasLandmark = !!metric?.landmark;
    // A landmark that is also a hub carries both on one button.
    t.hasHub = !!metric?.hub && !metric.landmark;
    t.height = heightOf(t.sample, display);
    t.priority = id === display.selection ? PRIORITY.selection : id === display.preview ? PRIORITY.preview :
      display.lit.has(id) || route.has(id) ? PRIORITY.lit :
      display.incoming?.has(id) ? PRIORITY.incoming : display.outgoing?.has(id) ? PRIORITY.outgoing : PRIORITY.normal;
    return;
  }
  // Keep the original plot coordinates and tree. Only matching children
  // contribute to aggregate labels, colour, priority and silhouette.
  let best: Tile | undefined;
  t.count = 0;
  t.height = 0;
  t.hasLandmark = t.hasHub = false;
  for (const child of t.children) {
    styleTree(child, display, route);
    if (!child.count) continue;
    t.count += child.count;
    t.hasLandmark ||= !!child.hasLandmark;
    t.hasHub ||= !!child.hasHub;
    t.height = Math.max(t.height, child.height);
    if (!best || child.priority > best.priority || (child.priority === best.priority &&
        metricHeight(child.sample, display) > metricHeight(best.sample, display)))
      best = child;
  }
  if (best) {
    t.sample = best.sample;
    t.priority = best.priority;
  }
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

// Offer candidates to the same collision pass as selection and route labels.
// As in native LABEL_PRIORITY, folder names get a slot before standalone hubs.
export function offerLabels(
  tiles: Tile[], visible: Visible, mode: LabelMode, unit: number,
  place: (tile: Tile, kind: "file" | "hub" | "folder" | "group") => void,
  full: () => boolean,
) {
  if (mode === "Off" || full()) return;
  const ordered = [...tiles].sort((a, b) => b.priority - a.priority || b.height - a.height);
  const hubs = new Set<Tile>();
  // Descend only visible marked branches of grouped tiles. Count attempts,
  // including collisions, against the same ten-hub limit as native.
  function marks(key: "hasLandmark" | "hasHub") {
    let left = 10;
    function visit(t: Tile) {
      if (!t[key] || !left || full() || !visible(t)) return;
      if (t.children) t.children.forEach(visit);
      else {
        left--;
        if (key === "hasHub") hubs.add(t);
        place(t, key === "hasHub" ? "hub" : "file");
      }
    }
    for (const t of ordered) {
      if (!left || full()) break;
      visit(t);
    }
  }
  if (mode !== "Folders") marks("hasLandmark");
  const folders = new Set<Plot>();
  if (mode === "Folders" || (mode === "Auto" && unit < 30)) {
    for (const t of ordered) {
      if (full()) return;
      const p = t.plot;
      if (p && !folders.has(p) && (mode === "Folders" || p.files.length > 1)) {
        folders.add(p);
        place(t, "folder");
      }
    }
  }
  if (mode !== "Folders") marks("hasHub");
  for (const t of ordered) {
    if (full()) return;
    if (t.plot && folders.has(t.plot)) continue;
    if (t.children) place(t, "group");
    // Remaining hubs can still get ordinary file names at file detail.
    else if (mode !== "Folders" && !t.hasLandmark && !hubs.has(t)) place(t, "file");
  }
}

// Refine breadth first. Keep a parent in place when splitting it would
// exceed the budget, so no branch is silently truncated at the limit.
export function frameTiles(root: Tile, visible: Visible, unit: number) {
  const inView = (t: Tile) => t.count > 0 && visible(t);
  const queue = inView(root) ? [root] : [];
  const drawn: Tile[] = [];
  for (let i = 0; i < queue.length; i++) {
    const t = queue[i];
    if (t.children && (t.count === 1 || Math.max(t.width, t.depth) * unit > 12)) {
      const parts = t.children.filter(inView);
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
    if (!t.count || !visible(t)) return;
    if (t.children) t.children.forEach(visit);
    else ids.add(t.sample.id);
  }
  visit(root);
  return ids;
}

export type Ribbon = {
  from: Block;
  to: Block;
  kind: "route" | "incoming" | "outgoing";
  confidence?: Confidence;
  bundle?: Point & { count: number };
};

export function routeStart(options: Display, budget: number) {
  const stop = options.selection ? options.route.indexOf(options.selection) : 0;
  return Math.max(0, Math.min(stop - Math.floor(budget / 2), options.route.length - budget));
}

// Fold the weakest tail into folder bundles, then repository bundles if
// necessary. Never mix directions or confidence levels in a single line.
function bundle(lines: Ribbon[], budget: number, byFolder: boolean) {
  const groups = new Map<string, Ribbon>();
  while (lines.length && lines.length + groups.size > budget) {
    const line = lines.pop()!;
    const peer = line.kind === "incoming" ? line.from : line.to;
    const key = line.kind + "/" + line.confidence + "/" + (byFolder ? peer.folder : "");
    const other = groups.get(key);
    if (other) {
      const a = line.bundle ?? { x: peer.x, z: peer.z, count: 1 };
      const b = other.bundle ?? (other.kind === "incoming" ? other.from : other.to);
      const n = other.bundle?.count ?? 1;
      const count = a.count + n;
      line.bundle = {
        x: (a.x * a.count + b.x * n) / count,
        z: (a.z * a.count + b.z * n) / count,
        count,
      };
    }
    groups.set(key, line);
  }
  return lines.concat(Array.from(groups.values()).reverse());
}

export function ribbons(city: City, options: Display) {
  const path: Ribbon[] = [];
  const shown = (id: string) => !options.matched || options.matched.has(id) ? city.byId.get(id) : undefined;
  const start = routeStart(options, MAX_RIBBONS + 1);
  const end = Math.min(options.route.length, start + MAX_RIBBONS + 1);
  for (let i = start + 1; i < end; i++) {
    // Never splice a new link across an excluded intermediate stop.
    const from = shown(options.route[i - 1]), to = shown(options.route[i]);
    if (from && to && from !== to)
      path.push({ from, to, kind: "route", confidence: options.routeConfidence?.[i] ?? undefined });
  }
  const selected = options.selection && shown(options.selection);
  const budget = MAX_RIBBONS - path.length;
  if (!selected || !budget) return path;
  let lines: Ribbon[] = [];
  const incoming = options.incoming?.values(), outgoing = options.outgoing?.values();
  // Interleave equal-strength links so a large fan-in cannot hide all uses.
  for (;;) {
    const source = incoming?.next().value, target = outgoing?.next().value;
    if (!source && !target) break;
    const from = source && shown(source), to = target && shown(target);
    if (from && from !== selected)
      lines.push({ from, to: selected, kind: "incoming", confidence: options.incomingConfidence?.get(from.id) });
    if (to && to !== selected)
      lines.push({ from: selected, to, kind: "outgoing", confidence: options.outgoingConfidence?.get(to.id) });
  }
  if (lines.length > budget) {
    lines.sort((a, b) => strength[b.confidence ?? "possible"] - strength[a.confidence ?? "possible"]);
    lines = bundle(lines, budget, true);
    if (lines.length > budget) lines = bundle(lines, budget, false);
  }
  return path.concat(lines.slice(0, budget));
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
