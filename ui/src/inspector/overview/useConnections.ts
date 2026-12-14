// The connections of the selected node for the Overview rows (#447). Fetched
// again when the links changed for this node (`linksChanged`, #422): a file's
// own change, or a change too wide to list. A container is always refetched.

import { useEffect, useRef, useState } from "react";
import { api, type NodeRef } from "../../api/client.ts";
import type { LinkRow } from "../../api/frame.ts";
import { useLinks } from "../../state/selectors.ts";
import { createLatest } from "../overview.ts";

export interface ConnectionsState {
  /** `null` until the first answer, and while the connections are not found yet. */
  rows: LinkRow[] | null;
  failed: boolean;
}

export function useConnections(node: NodeRef, file?: string): ConnectionsState {
  const { id, kind } = node;
  const links = useLinks();
  const [state, setState] = useState<{ id: string; rows: LinkRow[] | null; failed: boolean } | null>(null);
  const latest = useRef(createLatest());
  const container = kind !== "file" && kind !== "symbol";
  const hit = container || links.more || links.nodes.includes(id) || (file != null && links.nodes.includes(file));
  const last = useRef(0);
  if (hit) last.current = Math.max(last.current, links.generation);
  const touched = last.current;
  // A symbol's edges change with its file's.
  const ready = links.phase;

  useEffect(() => {
    const ticket = latest.current.begin();
    api
      .getConnections(id)
      .then((frame) => {
        if (latest.current.current(ticket)) setState({ id, rows: frame.rows, failed: false });
      })
      .catch(() => {
        // Not found, or the connections are not computed yet: no rows, no log.
        if (latest.current.current(ticket)) setState((old) => ({ id, rows: old?.id === id ? old.rows : null, failed: true }));
      });
  }, [id, touched, ready]);

  return state?.id === id ? { rows: state.rows, failed: state.failed } : { rows: null, failed: false };
}
