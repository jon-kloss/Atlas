import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api/client";
import { rankedRowsOf } from "../inspector/overview";
import { useLensInfos } from "../regions/lensInfo";
import { pageStorage, repoKey } from "../search/recent";
import {
  useActiveTheme, useChangedFiles, useIndex, useLayoutGeneration, useLens,
} from "../state/selectors";
import { blocks } from "../strings/blocks";
import { layoutCity, saveLayout, type City } from "./geometry";
import { loadMetrics } from "./metrics";

export function useCity(repo: { name: string; rootLabel: string }) {
  const generation = useLayoutGeneration();
  const changed = useChangedFiles();
  const phase = useIndex().phase;
  const lens = useLens();
  const theme = useActiveTheme();
  const [retry, refresh] = useState(0);
  const { lenses, loaded, failed } = useLensInfos(retry);
  const info = lenses.find((l) => l.id === lens);
  const [result, setResult] = useState<{ city: City; total: number }>();
  const [error, setError] = useState("");
  const lastCity = useRef<City | null>(null);
  const storageKey = "atlas.blocks.layout.v1:" + repoKey(repo.name, repo.rootLabel);

  useEffect(() => {
    if (phase !== "ready") return;
    let current = true;
    setError("");
    void api.listRankedFiles(null, "size", true).then((frame) => {
      if (!current) return;
      const storage = pageStorage();
      let saved: string | null = null;
      if (!lastCity.current) {
        try { saved = storage?.getItem(storageKey) ?? null; } catch { /* private browsing */ }
      }
      const city = layoutCity(rankedRowsOf(frame), lastCity.current ?? saved);
      lastCity.current = city;
      setResult({ city, total: frame.meta.total });
      if (city.blocks.length && storage) {
        try { storage.setItem(storageKey, saveLayout(city)); } catch { /* keep this session's slots */ }
      }
    }).catch(() => { if (current) setError(blocks.loadFailed); });
    return () => { current = false; };
  }, [storageKey, generation, changed, phase, retry]);

  const ids = useMemo(() => result?.city.blocks.map((file) => file.id), [result]);
  // Ignore responses for a previous theme, lens or generation, including
  // messages sent while the index is being replaced.
  const request = useMemo(() => ({ lens, theme, info, ids, retry }), [lens, theme, info, ids, retry]);
  const [answer, setAnswer] = useState<{
    request: typeof request;
    metrics?: Awaited<ReturnType<typeof loadMetrics>>;
  }>();
  useEffect(() => {
    if (!request.ids?.length || !request.info) return;
    let current = true;
    void loadMetrics(request.lens, request.ids, request.theme).then(
      (metrics) => { if (current) setAnswer({ request, metrics }); },
      () => { if (current) setAnswer({ request }); },
    );
    return () => { current = false; };
  }, [request]);

  const metrics = request === answer?.request ? answer.metrics : undefined;
  const lensError = failed || (loaded && !info) || (request === answer?.request && !metrics);
  return { result, metrics, info, error: error || (lensError ? blocks.lensFailed : ""), reload: () => refresh((i) => i + 1) };
}
