import { useEffect, useMemo, useState } from "react";
import { api } from "../api/client";
import { litNodes } from "../state/litSet";
import {
  useFocusLinks, useHighlight, useHover, useLinks, useSearchOpen, useSelection,
} from "../state/selectors";
import type { City } from "./geometry";
import { connectedFiles, fileLookup } from "./relationships";

type Request = { key: string; files: ReturnType<typeof connectedFiles> };

export function useBlockFocus(city?: City) {
  const selection = useSelection();
  const focus = useFocusLinks();
  const links = useLinks();
  const highlight = useHighlight();
  const hover = useHover();
  const search = useSearchOpen();
  const find = useMemo(() => fileLookup(city), [city]);
  const active = find(selection);
  const preview = search ? find(hover) : undefined;
  const [result, setResult] = useState<Request>();
  const [failure, setFailure] = useState<string>();
  const ready = links.phase === "ready" || links.phase === "updating";
  // A symbol can have its own edges or stand for its containing file.
  const source = selection?.kind === "symbol" && focus.lit?.symbol ? selection.id : active;
  const key = ready && active && source && focus.lit?.node === selection?.id
    ? [source, links.generation, focus.includePossible].join("/")
    : undefined;

  useEffect(() => {
    if (!key || !source || !active) return;
    let live = true;
    setFailure(undefined);
    void api.getConnections(source).then(
      ({ rows }) => {
        if (live) setResult({ key, files: connectedFiles(rows, find, active, focus.includePossible) });
      },
      () => { if (live) setFailure(key); },
    );
    return () => { live = false; };
  }, [source, key, active, find, focus.includePossible]);

  const files = key && key === result?.key ? result.files : undefined;
  const highlighted = useMemo(() => {
    if (focus.lit || !highlight) return new Set<string>();
    return new Set(litNodes(highlight.label).filter((id) => city?.byId.has(id)));
  }, [city, highlight, focus.lit]);
  return {
    active, preview, find, highlighted, files,
    failed: key != null && key === failure,
  };
}
