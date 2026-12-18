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
export type City = ReturnType<typeof layoutCity>;

const compare = (a: string, b: string) => (a < b ? -1 : a > b ? 1 : 0);

// Directory plots are packed in shelves. Sort by path within each plot so a
// change to a metric never moves a file. Coordinates are in file pitches.
export function layoutCity(rows: readonly RankedRow[]) {
  const folders = new Map<string, RankedRow[]>();
  for (const row of rows) {
    const end = row.path.lastIndexOf("/");
    const folder = end < 0 ? "." : row.path.slice(0, end);
    if (!folders.has(folder)) folders.set(folder, []);
    folders.get(folder)!.push(row);
  }
  const plots: Plot[] = [];
  const blocks: Block[] = [];
  let area = 0;
  for (const [name, files] of folders) {
    const cols = Math.ceil(Math.sqrt(files.length * 1.24));
    const width = cols + 0.6,
      depth = Math.ceil(files.length / cols) + 0.6;
    area += (width + 1) * (depth + 1);
    const sorted = files.sort((a, b) => compare(a.path, b.path) || compare(a.id, b.id));
    plots.push({
      name,
      x: 0,
      z: 0,
      width,
      depth,
      files: sorted.map((row, i) => ({
        ...row,
        folder: name,
        name: row.path.split("/").at(-1)!,
        x: (i % cols) + 0.8,
        z: Math.floor(i / cols) + 0.8,
        height: 0.22 + Math.min(4.6, Math.sqrt(Math.max(0, row.value)) / 14),
      })),
    });
  }
  plots.sort((a, b) => b.depth - a.depth || compare(a.name, b.name));
  let width = 0,
    depth = 0,
    x = 0,
    z = 0;
  const wrap = Math.sqrt(area * 1.45);
  for (const p of plots) {
    if (x && x + p.width > wrap) {
      x = 0;
      z = depth + 1;
    }
    p.x = x + p.width / 2;
    p.z = z + p.depth / 2;
    for (const b of p.files) {
      b.x += x;
      b.z += z;
      blocks.push(b);
    }
    width = Math.max(width, x + p.width);
    depth = Math.max(depth, z + p.depth);
    x += p.width + 1;
  }
  return { blocks, plots, width, depth, byId: new Map(blocks.map((b) => [b.id, b])) };
}

export function matches(blocks: readonly Block[], query: string) {
  const words = query.trim().toLowerCase().split(/\s+/);
  return blocks.filter((b) => words.every((word) => b.path.toLowerCase().includes(word)));
}
