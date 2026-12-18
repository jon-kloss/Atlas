import { api } from "../api/client";
import { matches, type City, type Block } from "./geometry";

export type Item = { id: string; path: string; detail?: string; line?: number };
export const suggestions = [
  "Trace a stack",
  "Teach me this repository",
  "What depends on this?",
  "Find authentication",
  "Where should I start?",
  "Explain this file",
  "Review a diff",
  "Why is this here?",
  "What if this fails?",
  "Write this down",
  "What can Atlas verify?",
];

export function extractReferences(city: City, input: string, diff: boolean): Item[] {
  const byPath = new Map(city.blocks.map((b) => [b.path, b]));
  const seen = new Set<string>(),
    rows: Item[] = [];
  for (const line of input.split(/\r?\n/)) {
    const found = diff
      ? line.match(/^(?:\+\+\+|---) (?:[ab]\/)?([^\t]+)|^diff --git a\/.+ b\/(.+)$/)
      : line.match(/(?:^|[ (])([^()]+?):(\d+)(?::\d+)?\)?\s*$/);
    if (!found) continue;
    let path = (found[1] || found[2]).trim().replaceAll("\\", "/");
    if (diff && path === "/dev/null") continue;
    // Resolve only existing repository paths. A pasted absolute path is
    // never passed to a filesystem command.
    while (!byPath.has(path) && path.includes("/")) path = path.slice(path.indexOf("/") + 1);
    const block = byPath.get(path);
    if (!block || seen.has(block.id)) continue;
    seen.add(block.id);
    const n = diff ? 0 : Number(found[2]);
    rows.push({ id: block.id, path: block.path, line: n > 0 && n < 0x80000000 ? n : undefined });
  }
  return rows;
}

export async function answerFor(
  city: City,
  file: Block | undefined,
  q: string,
): Promise<{ title: string; items: Item[] }> {
  const result = (title: string, items: Item[] = []) => ({ title, items });
  if (/verify|limitations|can't answer/i.test(q))
    return result(
      "Atlas reads the local index. It can show paths, symbols, history and possible impact. It cannot prove runtime behaviour or intent. No model or network service is connected.",
    );
  if (/largest|biggest|most lines/i.test(q))
    return result("Largest files by line count", [...city.blocks].sort((a, b) => b.value - a.value).slice(0, 10));
  if (/where should i start|teach me|show me around/i.test(q)) {
    const brief = await api.getBriefing();
    const places = new Map<string, Item>();
    for (const stop of brief.tour)
      for (const node of [...stop.camera, ...stop.focus]) {
        if (node.path && !places.has(node.id))
          places.set(node.id, { id: node.id, path: node.path, detail: stop.lines[0] });
      }
    return result(
      brief.rows
        .flatMap((row) => row.lines)
        .slice(0, 2)
        .join(" ") || "Starting points from the repository briefing",
      Array.from(places.values()).slice(0, 12),
    );
  }
  if (/impact|depends on|calls this|uses this|blast radius|breaks|what if/i.test(q)) {
    if (!file) return result("Select a file on the map first.");
    const outage = /what if/i.test(q);
    const frame = await api.getBlastRadius(file.id, outage ? 3 : 1, false);
    return result(
      frame.meta.total +
        " " +
        (outage
          ? "possible dependants within three steps. Static links cannot establish a runtime outage."
          : "direct dependants of " + file.path),
      frame.rows.map((r) => ({ ...r, detail: "Depth " + r.depth })),
    );
  }
  if (/dependencies|imports|connections|calls|uses/i.test(q)) {
    if (!file) return result("Select a file on the map first.");
    const frame = await api.getConnections(file.id);
    const rows = frame.rows.filter((r) => r.direction === "out");
    return result(
      rows.length + " outgoing connections from " + file.path,
      rows.map((r) => ({
        id: r.id,
        path: r.path,
        detail: [r.edgeKind, r.confidence].filter(Boolean).join(" · "),
      })),
    );
  }
  if (/history|why is/i.test(q)) {
    if (!file) return result("Select a file to see its history.");
    const history = await api.getHistory(file.id);
    return result(
      history.commits +
        " commits touched " +
        file.path +
        ". " +
        (history.together.length ? "These files often changed with it." : "No co-changes recorded."),
      history.together,
    );
  }
  if (/explain|what does/i.test(q)) {
    if (!file) return result("Select the file to explain.");
    const info = await api.getOverview(file.id);
    if (info.kind !== "file") return result("This file has no indexed overview.");
    return result(
      [
        file.path,
        info.language,
        info.kindOfFile,
        info.lines == null ? null : info.lines + " lines",
        info.symbolsTotal + " symbols",
      ]
        .filter(Boolean)
        .join(" · "),
      info.symbols.map((symbol) => ({
        id: file.id,
        path: file.path,
        detail: symbol.subkind + " " + symbol.name,
        line: symbol.startLine,
      })),
    );
  }
  const term = q.replace(/^(find|where is|where does|show me|search for)\s+/i, "").replace(/( happen)?\?$/, "");
  const names = matches(city.blocks, term);
  if (names.length) return result(names.length + " matching file paths for “" + term + "”", names);
  const found = await api.searchNames(term, 50);
  if (found.cancelled) return result("A newer search replaced this one.");
  return result(
    found.total + " matches in the name index for “" + term + "”",
    found.hits.map((h) => ({ id: h.id, path: h.path || h.text, detail: h.text })),
  );
}
