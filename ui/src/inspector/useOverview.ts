// The overview of the selected node (#138). The answer is kept with the id it
// was asked for: one that is not for the current selection is dropped, and
// the previous content stays (marked stale) until the new answer arrives, so
// the panel never flashes empty.

import { useEffect, useRef, useState } from "react";
import { api, type NodeRef, type Overview } from "../api/client.ts";
import { useChangedFiles } from "../state/selectors.ts";
import { createLatest } from "./overview.ts";

export interface OverviewState {
  /** The overview and the id it is for; `null` before the first answer. */
  shown: { id: string; overview: Overview } | null;
  /** The newest request failed, or the node has no overview in M1. */
  failed: boolean;
  /** An answer for the selection is not in yet. */
  pending: boolean;
}

export function useOverview(selection: NodeRef | null): OverviewState {
  const id = selection?.id ?? null;
  const [shown, setShown] = useState<OverviewState["shown"]>(null);
  const [failed, setFailed] = useState(false);
  const [answered, setAnswered] = useState<string | null>(null);
  const latest = useRef(createLatest());
  const changed = useChangedFiles();
  // Fetch again when a change on disk touched the selected node (#141).
  // A module, district or region holds many files: any change can alter its totals.
  const container = selection?.kind === "module" || selection?.kind === "unit" || selection?.kind === "region";
  const hit = id != null && (container || changed.more || changed.nodes.includes(id));
  // Only moves forward, so a change elsewhere does not fetch again.
  const lastHit = useRef(0);
  if (hit) lastHit.current = Math.max(lastHit.current, changed.generation);
  const touched = lastHit.current;

  useEffect(() => {
    if (id == null) {
      latest.current.begin();
      setShown(null);
      setFailed(false);
      setAnswered(null);
      return;
    }
    const ticket = latest.current.begin();
    api
      .getOverview(id)
      .then((overview) => {
        if (!latest.current.current(ticket)) return;
        setShown({ id, overview });
        setFailed(false);
        setAnswered(id);
      })
      .catch((e: unknown) => {
        if (!latest.current.current(ticket)) return;
        // A node with no overview (or an error from Rust) is not logged.
        if (!(typeof e === "object" && e !== null && "error" in e)) {
          console.error("atlas: could not load the overview", e);
        }
        setShown(null);
        setFailed(true);
        setAnswered(id);
      });
  }, [id, touched]);

  return { shown, failed, pending: id != null && answered !== id };
}
