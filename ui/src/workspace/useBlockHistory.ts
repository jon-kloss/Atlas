import { useEffect, useRef } from "react";
import type { City } from "./geometry";

// Native camera positions are in a different coordinate system. Keep a
// bounded back/forward list of stable file IDs for the lifetime of this view.
export function useBlockHistory(city: City | undefined, id: string | undefined, pick: (id: string) => void) {
  const history = useRef<{ ids: string[]; index: number }>({ ids: [], index: -1 });
  useEffect(() => {
    if (!id) return;
    const h = history.current;
    if (h.ids[h.index] === id) return;
    h.ids.splice(h.index + 1, Infinity, id);
    if (h.ids.length > 100) h.ids.shift();
    h.index = h.ids.length - 1;
  }, [id]);
  return (delta: -1 | 1) => {
    const h = history.current;
    for (let i = h.index + delta; i >= 0 && i < h.ids.length; i += delta) {
      if (city?.byId.has(h.ids[i])) {
        h.index = i;
        pick(h.ids[i]);
        return;
      }
    }
  };
}
