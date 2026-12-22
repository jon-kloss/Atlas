import { useEffect, useMemo, useState } from "react";
import type { LensId, Theme } from "../../api/client";
import { pageStorage } from "../../search/recent";
import { useHistory, useLinks, useTimeWindow } from "../../state/selectors";
import { gitLenses } from "../../strings/gitLenses";
import { filterStrings as t } from "../../strings/lensFilters";
import type { City } from "../geometry";
import { loadFilterFacts } from "../filterFacts";
import { describe, empty, evaluate, inspectTree, validTree, type Facts, type Group } from "./rules";
import { keyFor, readSaved, writeSaved, type Preset } from "./saved";

interface Input {
  repo: { name: string; rootLabel: string };
  city: City | undefined;
  total: number | undefined;
  lens: LensId;
  theme: Theme;
  selectedId: string | undefined;
}

function initial(key: string) {
  return { key, group: empty(), saved: readSaved(pageStorage(), key), name: "", original: "", message: "" };
}

const connection = new Set<LensId>(["dependencies", "structure", "cycles", "unused"]);
const historyFields = new Set<LensId>(["age", "owners", "knowledgeRisk", "churn"]);

function useFacts(city: City | undefined, theme: Theme, key: string, columns: string) {
  const links = useLinks();
  const history = useHistory();
  const timeWindow = useTimeWindow();
  const [attempt, retry] = useState(0);
  // Reuse a column when typing a threshold, duplicating a condition, or
  // changing the visual lens. Don't retain facts across index revisions.
  const cache = useMemo(() => new Map<LensId, ReturnType<typeof loadFilterFacts>>(), [
    city, theme, key, links.phase, links.measuresCurrent, links.generation, timeWindow,
    history.phase, history.generation, attempt,
  ]);
  const request = useMemo(() => ({
    cache, sources: columns ? columns.split(",") as LensId[] : [],
    linksReady: links.phase === "ready" && links.measuresCurrent,
    historyPhase: history.phase,
  }), [cache, columns, links.phase, links.measuresCurrent, history.phase]);
  const [answer, setAnswer] = useState<{ request: typeof request; facts: Facts; failed: LensId[] }>();
  useEffect(() => {
    if (!city || !request.sources.length) return;
    let current = true;
    const facts: Facts = new Map();
    const failed: LensId[] = [];
    const ids = city.blocks.map(b => b.id);
    void Promise.all(request.sources.map(async lens => {
      if (connection.has(lens) && !request.linksReady) return;
      if (historyFields.has(lens) && request.historyPhase !== "ready" &&
        !(request.historyPhase === "blaming" && (lens === "age" || lens === "churn"))) return;
      try {
        const query = request.cache.get(lens) ?? loadFilterFacts(ids, lens, theme);
        request.cache.set(lens, query);
        facts.set(lens, await query);
      } catch {
        failed.push(lens);
      }
    })).then(() => { if (current) setAnswer({ request, facts, failed }); });
    return () => { current = false; };
  }, [request, city, theme]);

  const result = answer?.request === request ? answer : undefined;
  return {
    facts: result?.facts,
    failed: result?.failed,
    retry: () => retry(i => i + 1),
    timeWindow,
    partial: !history.complete && (history.phase === "ready" || history.phase === "blaming"),
  };
}

const noFacts: Facts = new Map();

export function useLensFilters({ repo, city, total, lens, theme, selectedId }: Input) {
  const key = keyFor(repo.name, repo.rootLabel);
  const [state, set] = useState(() => initial(key));
  if (state.key !== key) set(initial(key));
  const { group, saved, name, original } = state;
  const { sources, count } = useMemo(() => inspectTree(group), [group]);
  const active = validTree(group);
  const data = useFacts(city, theme, key, sources.join(","));
  const facts = sources.length ? data.facts : noFacts;
  const loading = active && (!facts || !city);
  const windowLabel = gitLenses.window[data.timeWindow];
  const summary = active ? describe(group, windowLabel) : "";
  const result = useMemo(() => {
    if (!active || !facts || !city) return { matched: undefined, unknown: 0 };
    const matched = new Set<string>();
    let unknown = 0;
    for (const file of city.blocks) {
      const match = evaluate(group, file, facts);
      if (match) matched.add(file.id);
      else if (match === null) unknown++;
    }
    return { matched, unknown };
  }, [active, group, city, facts]);

  // A second window may have added, changed or removed a filter while the
  // panel was open. Rebase this one edit on the latest catalogue and refuse
  // to replace a version the user never saw. Keep the draft on conflict.
  function save(action: "save" | "delete" | "reset") {
    const store = pageStorage();
    const latest = readSaved(store, key);
    const label = action === "save" ? name.trim() : original;
    const previous = saved?.find(item => item.name === label);
    const current = latest?.find(item => item.name === label);
    if (action === "reset" ? latest !== null :
      JSON.stringify(previous) !== JSON.stringify(current)) {
      set({ ...state, saved: latest, original: "", message: t.conflict });
      return;
    }
    if (action !== "reset" && !latest) {
      set({ ...state, message: t.readFailed });
      return;
    }
    const items: Preset[] = latest ?? [];
    if (action === "save") {
      if (!label || !active) return;
      if (current && original !== label) {
        set({ ...state, message: t.duplicate });
        return;
      }
      if (current) current.group = group;
      else items.push({ name: label, group });
    } else if (action === "delete" && current) {
      items.splice(items.indexOf(current), 1);
    }
    if (!writeSaved(store, key, items)) {
      set({ ...state, message: t.writeFailed });
      return;
    }
    const nextName = action === "save" ? label : "";
    const message = action === "save" ? t.savedHere : action === "delete" ? t.deleted : t.resetDone;
    set({ ...state, saved: items, original: nextName, name: nextName, message });
  }

  return {
    ...state, ...result, summary, active, loading, count, facts, sources, lens, editing: !!group.rules.length,
    total, mapped: city?.blocks.length ?? 0, selected: selectedId ? city?.byId.get(selectedId) : undefined,
    failed: data.failed, retry: data.retry,
    windowLabel,
    partial: data.partial && sources.some(l => historyFields.has(l)),
    edit: (group: Group) => set({ ...state, group, message: "" }),
    rename: (name: string) => set({ ...state, name, message: "" }),
    clear: () => set({ ...state, group: empty(), name: "", original: "", message: "" }),
    pick: (name: string) => {
      const group = saved?.find(item => item.name === name)?.group ?? empty();
      set({ ...state, group, original: name, name, message: "" });
    },
    save: () => save("save"),
    remove: () => save("delete"),
    resetSaved: () => save("reset"),
  };
}

export type LensFilters = ReturnType<typeof useLensFilters>;
