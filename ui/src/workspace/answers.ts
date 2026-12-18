import { api } from "../api/client";
import { connectionsStrings, inspectorStrings } from "../strings";
import { blocks as t } from "../strings/blocks";
import type { Item } from "./evidence";
import { matches, type City, type Block } from "./geometry";
import type { IndexQuestion } from "./questions";

export type Answer = { title: string; items: Item[] };

export function result(title: string, items: Item[] = [], total = items.length): Answer {
  return { title: total > items.length ? title + ". " + t.partial(items.length, total) : title, items };
}

export async function answerFor(city: City, file: Block | undefined, q: IndexQuestion): Promise<Answer> {
  switch (q.action) {
    case "limits":
      return result(t.limits);
    case "largest":
      return result(t.largest, [...city.blocks].sort((a, b) => b.value - a.value).slice(0, 10));
    case "tour":
    case "start": {
      const brief = await api.getBriefing();
      const places = new Map<string, Item>();
      for (const stop of brief.tour)
        for (const node of [...stop.camera, ...stop.focus]) {
          if (node.path && !places.has(node.id))
            places.set(node.id, { id: node.id, path: node.path, detail: stop.lines[0] });
        }
      return result(
        brief.rows.flatMap((row) => row.lines).slice(0, 2).join(" ") || t.briefing,
        Array.from(places.values()).slice(0, 12),
      );
    }
    case "impact":
    case "dependants": {
      if (!file) return result(t.select);
      const outage = q.action === "impact";
      const frame = await api.getBlastRadius(file.id, outage ? 3 : 1, false);
      return result(
        outage ? t.impact(frame.meta.total) : t.dependants(frame.meta.total, file.path),
        frame.rows.map((r) => ({ id: r.id, path: r.path, detail: t.depth(r.depth) })),
        frame.meta.total,
      );
    }
    case "imports": {
      if (!file) return result(t.select);
      const { rows, meta } = await api.getConnections(file.id);
      if (meta.summary.query !== "connections") return result(t.unavailable);
      const count = meta.summary.groups.reduce((n, g) => g.direction === "out" ? n + g.nodes : n, 0);
      return result(
        t.outgoing(count, file.path),
        rows.filter((r) => r.direction === "out").map((r) => ({
          id: r.id,
          path: r.path,
          detail: [
            r.edgeKind && connectionsStrings.kind[r.edgeKind],
            r.confidence && connectionsStrings.confidence[r.confidence],
          ].filter(Boolean).join(" · "),
        })),
        count,
      );
    }
    case "history": {
      if (!file) return result(t.select);
      const history = await api.getHistory(file.id);
      return result(t.history(history.commits, file.path, !!history.together.length), history.together);
    }
    case "explain": {
      if (!file) return result(t.select);
      const info = await api.getOverview(file.id);
      if (info.kind !== "file") return result(t.noOverview);
      return result(
        [
          file.path,
          info.language,
          inspectorStrings.fileKind[info.kindOfFile],
          info.lines == null ? null : t.lines(info.lines),
          t.symbols(info.symbolsTotal),
        ].filter(Boolean).join(" · "),
        info.symbols.map((symbol) => ({
          id: file.id,
          path: file.path,
          detail: symbol.subkind + " " + symbol.name,
          line: symbol.startLine,
        })),
        info.symbolsTotal,
      );
    }
    case "authentication":
    case "search": {
      const term = q.action === "search" ? q.term : "authentication";
      if (!term) return result(t.askHelp);
      const names = matches(city.blocks, term);
      if (names.length) return result(t.paths(names.length, term), names);
      const found = await api.searchNames(term, 50);
      if (found.cancelled) return result(t.replaced);
      return result(
        t.names(found.total, term),
        found.hits.map((h) => ({ id: h.id, path: h.path || h.text, detail: h.text })),
        found.total,
      );
    }
  }
}
