import type { Confidence } from "../api/bindings";
import type { City } from "./geometry";

export type Item = { id: string; path: string; detail?: string; line?: number; confidence?: Confidence | null };

// Accept an absolute frame only under the open repository. A relative or
// home-shortened root label cannot establish where an absolute path starts.
function stackPath(raw: string, rootLabel: string) {
  const path = raw.replaceAll("\\", "/").replace(/^\.\//, "");
  if (!/^(?:[a-z]:)?\//i.test(path)) return path;
  const root = rootLabel.replaceAll("\\", "/").replace(/\/+$/, "") + "/";
  if (!rootLabel || !path.startsWith(root)) return;
  return path.slice(root.length);
}

function diffPath(line: string) {
  // Strip only the known Git header prefix. Never retry a shorter suffix.
  const header = line.match(/^(---|\+\+\+) ([^\t]+)(?:\t.*)?$/);
  if (!header) return line.match(/^diff --git a\/.+? b\/(.+)$/)?.[1];
  const prefix = header[1] === "---" ? "a/" : "b/";
  const path = header[2];
  if (path === "/dev/null") return;
  return path.startsWith(prefix) ? path.slice(2) : path;
}

export function extractReferences(city: City, input: string, diff: boolean, rootLabel: string): Item[] {
  const byPath = new Map(city.blocks.map((b) => [b.path, b]));
  const seen = new Set<string>();
  const rows: Item[] = [];
  let oldLines = 0, newLines = 0;
  for (const line of input.split(/\r?\n/)) {
    let path: string | undefined;
    let number: number | undefined;
    if (diff) {
      // A deleted "-- a/..." or added "++ b/..." looks exactly like a
      // header. Count both sides so plain unified diffs can span files.
      const hunk = line.match(/^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@/);
      if (hunk) {
        oldLines = Number(hunk[1] ?? 1);
        newLines = Number(hunk[2] ?? 1);
        continue;
      }
      if (line.startsWith("diff --git ")) oldLines = newLines = 0;
      if (oldLines > 0 || newLines > 0) {
        if (line.startsWith(" ") || line.startsWith("-")) oldLines--;
        if (line.startsWith(" ") || line.startsWith("+")) newLines--;
        continue;
      }
      path = diffPath(line);
    } else {
      const frame = line.trim().replace(/^at\s+/, "").replace(/^[^()]*\((.*)\)$/, "$1");
      const match = frame.match(/^(.+?):(\d+)(?::\d+)?$/);
      if (!match) continue;
      path = stackPath(match[1], rootLabel);
      number = Number(match[2]);
      if (number < 1 || number >= 0x80000000) continue;
    }
    const block = path && byPath.get(path);
    if (!block) continue;
    const key = block.id + ":" + number;
    if (seen.has(key)) continue;
    seen.add(key);
    rows.push({ id: block.id, path: block.path, line: number });
  }
  return rows;
}
