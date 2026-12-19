import { api } from "../api/client";
import { connectionsStrings, inspectorStrings } from "../strings";
import { blocks as t } from "../strings/blocks";
import type { Item } from "./evidence";
import { matches, type City, type Block } from "./geometry";
import { looksLikePath, type FileQuestion, type IndexQuestion } from "./questions";

export type Answer = {
  title: string;
  items: Item[];
  activity?: string;
  destination?: Block;
  choose?: FileQuestion;
};

export function result(title: string, items: Item[] = [], total = items.length, activity?: string): Answer {
  if (total > items.length) return { title: title + ". " + t.partial(items.length, total), items, activity };
  return { title, items, activity };
}

function mapped(city: City, item: { id: string; path?: string | null }) {
  return city.byId.get(item.id) ?? city.blocks.find((b) => b.path === item.path);
}

// A substring or a basename on a partial map can offer a choice, never
// authorize a jump or silently become the subject of a graph query.
function paths(city: City, term: string, partial: boolean) {
  const exact = city.blocks.find((b) => b.path === term);
  if (exact) return { candidates: [exact], destination: exact };
  const name = term.toLowerCase();
  const named = city.blocks.filter((b) => b.name.toLowerCase() === name);
  const candidates = named.length || looksLikePath(term) ? named : matches(city.blocks, term);
  return { candidates, destination: !partial && named.length === 1 ? named[0] : undefined };
}

export async function answerFor(city: City, selected: Block | undefined, q: IndexQuestion, partial = false): Promise<Answer> {
  let subject: Block | undefined;
  if ("target" in q && q.target) {
    const { candidates, destination } = paths(city, q.target, partial);
    if (!candidates.length) return result(t.notMapped(q.target), [], 0, t.matchedPaths);
    if (!destination) return { ...result(t.chooseFile(q.target), candidates), choose: q, activity: t.matchedPaths };
    subject = destination;
  }
  const file = subject ?? selected;

  // Only successful file lookups can provide a navigation destination.
  function fileResult(title: string, items: Item[], total: number, activity: string) {
    const answer = result(title, items, total, activity);
    if (subject) answer.destination = subject;
    else if ((q.action === "dependants" || q.action === "imports") && total === 1 && items.length === 1)
      answer.destination = mapped(city, items[0]);
    return answer;
  }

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
      return fileResult(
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
      return fileResult(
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
      return fileResult(t.history(history.commits, file.path, !!history.together.length),
        history.together, history.together.length, t.checkedHistory);
    }
    case "explain": {
      if (!file) return result(t.select);
      const info = await api.getOverview(file.id);
      if (info.kind !== "file") return result(t.noOverview);
      return fileResult(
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
      const { candidates, destination } = paths(city, term, partial);
      if (candidates.length)
        return { ...result(t.paths(candidates.length, term), candidates), activity: t.matchedPaths, destination };
      const found = await api.searchNames(term, 50);
      if (found.cancelled) return result(t.replaced);
      const hit = found.total === 1 && !found.truncated && !found.totalCapped ? found.hits[0] : undefined;
      const answer = result(
        t.names(found.total, term),
        found.hits.map((h) => ({ id: h.id, path: h.path || h.text, detail: h.text })),
        found.total, t.checkedNames,
      );
      if (hit && hit.tier === "exact" && (!looksLikePath(term) || hit.kind === "symbol"))
        answer.destination = mapped(city, hit);
      return answer;
    }
  }
}
