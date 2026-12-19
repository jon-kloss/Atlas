import { useEffect, useMemo, useState } from "react";
import { useLinks } from "../state/selectors";
import { blocks as t } from "../strings/blocks";
import { result, type Answer } from "./answers";

export interface Query {
  graph: boolean;
  run: () => Promise<Answer>;
}

// Save the question and its original target, not the current selection.
// A stale answer must also disappear from the map and the Share export.
export function useQuery(query: Query | undefined, loading: string, failure: string) {
  const links = useLinks();
  const revision = query?.graph ? links.generation : null;
  const phase = query?.graph ? links.phase : "ready";
  const request = useMemo(() => ({ query, revision, phase }), [query, revision, phase]);
  const [last, setLast] = useState<{ request: typeof request; answer: Answer }>();
  useEffect(() => {
    if (!request.query || request.phase !== "ready") return;
    let current = true;
    request.query.run().catch(() => result(failure)).then((answer) => {
      if (current) setLast({ request, answer });
    });
    return () => { current = false; };
  }, [request, failure]);
  if (last?.request === request) return { answer: last.answer, settled: true, checking: false };
  if (!query) return { answer: undefined, settled: false, checking: false };
  const message = phase === "ready" ? loading : phase === "updating" ? t.linksUpdating : t.linksOff;
  return { answer: result(message), settled: false, checking: phase === "ready" };
}
