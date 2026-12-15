// The lens descriptions (`list_lenses`, #135) for the panel and the legend.
// Fetched when the page starts and again when the index changes phase or the
// layout changes (the ranges and the units follow the files), and when new
// measures of the connections land (#444), so the legend never describes a
// city that is gone.

import { useEffect, useState } from "react";
import { api, type LensInfo } from "../api/client";
import { useChangedFiles, useIndex, useLayoutGeneration, useLinks, useRepo } from "../state/selectors";

export interface LensInfos {
  lenses: LensInfo[];
  /** The last fetch failed; `lenses` is whatever was known before. */
  failed: boolean;
  loaded: boolean;
}

export function useLensInfos(): LensInfos {
  const phase = useIndex().phase;
  const generation = useLayoutGeneration();
  // A change on disk can move the ranges without moving the layout.
  const changed = useChangedFiles();
  const repoName = useRepo()?.name ?? null;
  // Measures of the connections land without a file change.
  const links = useLinks();
  const measured = links.measuresCurrent;
  const linksPhase = links.phase;
  const [state, setState] = useState<LensInfos>({ lenses: [], failed: false, loaded: false });
  useEffect(() => {
    let live = true;
    api
      .listLenses()
      .then((lenses) => {
        if (live) setState({ lenses, failed: false, loaded: true });
      })
      .catch((e: unknown) => {
        console.error("atlas: could not list the lenses", e);
        if (live) setState((s) => ({ ...s, failed: true, loaded: true }));
      });
    return () => {
      live = false;
    };
  }, [phase, generation, repoName, changed, measured, linksPhase]);
  return state;
}
