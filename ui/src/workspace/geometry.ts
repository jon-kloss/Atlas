import type { RankedRow } from "../inspector/overview";

export type Block = RankedRow & { x: number; z: number; height: number; name: string; folder: string };
export interface Plot {
  name: string;
  x: number;
  z: number;
  width: number;
  depth: number;
  files: Block[];
}
export interface City {
  blocks: Block[];
  plots: Plot[];
  width: number;
  depth: number;
  byId: Map<string, Block>;
}

const compare = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);
type Shelf = [x: number, z: number, cols: number, rows: number, ...ids: (string | null)[]];

// Persist only the rectangles and their occupied slots. File names and
// metrics always come from the current index.
function shelves(city: City): Shelf[] {
  return city.plots.map((p) => {
    const cols = Math.floor(p.width), rows = Math.floor(p.depth);
    const x = Math.round(p.x - p.width / 2), z = Math.round(p.z - p.depth / 2);
    const ids: (string | null)[] = [];
    for (const b of p.files) ids[Math.floor(b.z - z) * cols + Math.floor(b.x - x)] = b.id;
    return [x, z, cols, rows, ...ids];
  });
}

export function saveLayout(city: City): string {
  return JSON.stringify(shelves(city));
}

function restore(raw: string): Shelf[] {
  try {
    const saved = JSON.parse(raw);
    if (!Array.isArray(saved)) return [];
    let right = 0, bottom = 0, row = 0;
    for (const shelf of saved) {
      if (!Array.isArray(shelf) || shelf.length < 5) return [];
      const [x, z, cols, rows, ...ids] = shelf;
      if (![x, z, cols, rows].every((v) => Number.isInteger(v) && v >= 0 && v <= 1_000_000) ||
          !cols || !rows || cols * rows > 100_000 || ids.length > cols * rows ||
          ids.some((id) => id !== null && typeof id !== "string")) return [];
      if (z === row ? x < right : z < bottom) return [];
      row = z;
      right = x + cols + 2;
      bottom = Math.max(bottom, z + rows + 2);
    }
    return saved;
  } catch {
    return [];
  }
}

function folderOf(path: string) {
  const end = path.lastIndexOf("/");
  return end < 0 ? "." : path.slice(0, end);
}

// Keep surviving files in their exact slots. Fill vacancies in a folder
// before adding another rectangle for overflow at the end of the city.
export function layoutCity(rows: readonly RankedRow[], previous?: City | string | null): City {
  const remaining = new Map(rows.map((row) => [row.id, row]));
  const plots: Plot[] = [];
  const blocks: Block[] = [];
  let width = 0, depth = 0, x = 0, z = 0;
  function place(name: string, left: number, top: number, cols: number, count: number, slots: RankedRow[]) {
    const w = cols + 0.6, d = count + 0.6;
    const files: Block[] = [];
    slots.forEach((row, i) => {
      const file = {
        ...row,
        folder: name,
        name: row.path.slice(row.path.lastIndexOf("/") + 1),
        x: left + (i % cols) + 0.8,
        z: top + Math.floor(i / cols) + 0.8,
        height: 0.22 + Math.min(4.6, Math.sqrt(Math.max(0, row.value)) / 14),
      };
      files.push(file);
      blocks.push(file);
    });
    plots.push({ name, x: left + w / 2, z: top + d / 2, width: w, depth: d, files });
    width = Math.max(width, left + w);
    depth = Math.max(depth, top + d);
    x = left + cols + 2;
    z = top;
  }

  const old = typeof previous === "string" ? restore(previous) : previous ? shelves(previous) : [];
  const kept = [];
  for (const [left, top, cols, count, ...ids] of old) {
    const slots: RankedRow[] = [];
    let name: string | undefined;
    ids.forEach((id, i) => {
      const row = id != null && remaining.get(id);
      if (!row) return;
      name ??= folderOf(row.path);
      if (name !== folderOf(row.path)) return;
      remaining.delete(row.id);
      slots[i] = row;
    });
    if (name !== undefined) kept.push({ left, top, cols, count, slots, name });
  }

  const folders = new Map<string, RankedRow[]>();
  for (const row of remaining.values()) {
    const name = folderOf(row.path);
    if (!folders.has(name)) folders.set(name, []);
    folders.get(name)!.push(row);
  }
  // Pop the smallest path first, even when the ranked frame changes order.
  for (const files of folders.values()) files.sort((a, b) => compare(b.path, a.path) || compare(b.id, a.id));
  for (const { left, top, cols, count, slots, name } of kept) {
    const pending = folders.get(name);
    for (let i = 0; pending?.length && i < cols * count; i++) slots[i] ??= pending.pop()!;
    place(name, left, top, cols, count, slots);
  }
  const additions = [];
  let area = width * depth;
  for (const [name, files] of folders) {
    if (!files.length) continue;
    const cols = Math.ceil(Math.sqrt(files.length * 1.24));
    const count = Math.ceil(files.length / cols);
    area += (cols + 2) * (count + 2);
    additions.push({ name, files, cols, count });
  }
  additions.sort((a, b) => b.count - a.count || compare(a.name, b.name));
  const wrap = Math.sqrt(area * 1.45);
  for (const { name, files, cols, count } of additions) {
    if (x && x + cols > wrap) {
      x = 0;
      z = Math.ceil(depth) + 1;
    }
    place(name, x, z, cols, count, files.reverse());
  }
  return { blocks, plots, width, depth, byId: new Map(blocks.map((b) => [b.id, b])) };
}

export function matches(blocks: readonly Block[], query: string) {
  const words = query.trim().toLowerCase().split(/\s+/);
  return blocks.filter((b) => words.every((word) => b.path.toLowerCase().includes(word)));
}
