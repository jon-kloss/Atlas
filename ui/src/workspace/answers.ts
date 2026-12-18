import { api } from "../api/client";
import { connectionsStrings, inspectorStrings } from "../strings";
import { blocks as t } from "../strings/blocks";
import type { Item } from "./evidence";
import { matches, type City, type Block } from "./geometry";
import type { FileQuestion, IndexQuestion } from "./questions";

export type Answer = {
  title: string;
  items: Item[];
  activity?: string;
  destination?: Block;
  choose?: FileQuestion;
  truncated?: boolean;
};

export function result(title: string, items: Item[] = [], total = items.length, activity?: string): Answer {
  if (total > items.length) return { title: title + ". " + t.partial(items.length, total), items, truncated: true, activity };
  return { title, items, activity };
}

// An exact repository path outranks a filename. Never use the first partial
// match as the subject of a graph query.
function paths(city: City, term: string) {
  const exact = city.blocks.find((b) => b.path === term);
  if (exact) return [exact];
  const named = city.blocks.filter((b) => b.name.toLowerCase() === term.toLowerCase());
  return named.length ? named : matches(city.blocks, term);
}

export async function answerFor(city: City, file: Block | undefined, q: IndexQuestion, partial = false): Promise<Answer> {
  if ("target" in q && q.target) {
    const candidates = paths(city, q.target);
    if (!candidates.length) return result(t.notMapped(q.target), [], 0, t.matchedPaths);
    if (candidates.length > 1 || (partial && candidates[0].path !== q.target))
      return { ...result(t.chooseFile(q.target), candidates), choose: q, activity: t.matchedPaths };
    const subject = candidates[0];
    const answer = await lookup(city, subject, q, partial);
    return answer.activity ? { ...answer, destination: subject } : answer;
  }
  const answer = await lookup(city, file, q, partial);
  if ((q.action === "dependants" || q.action === "imports") && !answer.truncated && answer.items.length === 1) {
    const only = answer.items[0];
    answer.destination = city.byId.get(only.id) ?? city.blocks.find((b) => b.path === only.path);
  }
  return answer;
}

async function lookup(city: City, file: Block | undefined, q: IndexQuestion, partial: boolean): Promise<Answer> {
  switch (q.action) {
    case "limits":
      return result(t.limits);
    case "largest":
      return { ...result(t.largest, [...city.blocks].sort((a, b) => b.value - a.value).slice(0, 10)), activity: t.checkedSize };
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
        Array.from(places.values()).slice(0, 12), undefined, t.checkedBriefing,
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
        frame.meta.total, t.checkedIncoming,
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
        count, t.checkedOutgoing,
      );
    }
    case "history": {
      if (!file) return result(t.select);
      const history = await api.getHistory(file.id);
      return result(t.history(history.commits, file.path, !!history.together.length), history.together, undefined, t.checkedHistory);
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
        info.symbolsTotal, t.checkedOverview,
      );
    }
    case "authentication":
    case "search": {
      const term = q.action === "search" ? q.term : "authentication";
      if (!term) return result(t.askHelp);
      const names = paths(city, term);
      if (names.length) {
        const only = names.length === 1 && (!partial || names[0].path === term);
        return { ...result(t.paths(names.length, term), names), activity: t.matchedPaths, destination: only ? names[0] : undefined };
      }
      const found = await api.searchNames(term, 50);
      if (found.cancelled) return result(t.replaced);
      const hit = found.total === 1 && !found.truncated && !found.totalCapped ? found.hits[0] : undefined;
      const answer = result(
        t.names(found.total, term),
        found.hits.map((h) => ({ id: h.id, path: h.path || h.text, detail: h.text })),
        found.total, t.checkedNames,
      );
      if (hit) answer.destination = city.byId.get(hit.id) ?? city.blocks.find((b) => b.path === hit.path);
      return answer;
    }
  }
}
