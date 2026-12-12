// The hover readout (#131, SDD 1 and 18.8): what is under the pointer, as
// text. In overlay layout a small card follows the pointer over the map; in
// docked layout no webview covers the map, so the same text is one line in
// the docked panel (#128 moves it into the docked top bar).
//
// Rust picks and publishes `hoverChanged`; this only shows it. The card
// never takes pointer events, sits beside the pointer and not under it, and
// hides while a button is held or the pointer is over a panel or outside
// the window. It follows the pointer with its own listener on the window,
// apart from the forwarding handlers (decision 0006).

import { useEffect, useRef, useState } from "react";
import type { NodeKind, NodeRef } from "../api/bindings";
import { useHover } from "../state/selectors";
import { atlasStore, type AtlasStore } from "../state/store";

const KIND: Record<NodeKind, string> = {
  region: "Region",
  unit: "Unit",
  module: "Module",
  file: "File",
  symbol: "Symbol",
  entry: "Entry point",
  external: "External",
  resource: "Resource",
};

/** The kind as the readout names it. */
export function kindLabel(kind: NodeKind): string {
  return KIND[kind] ?? kind;
}

/** Offset of the card from the pointer, CSS pixels: right and below. */
export const CARD_OFFSET = { x: 16, y: 20 } as const;
/** Width the card is placed for near the window's right and bottom edges. */
const CARD_ROOM = { x: 320, y: 80 } as const;

/**
 * Where the card goes for a pointer at (x, y) in a window of `w` by `h`:
 * below and right of the pointer, flipped to the other side near an edge so
 * it stays in the window and never sits under the cursor.
 */
export function cardPosition(
  x: number,
  y: number,
  w: number,
  h: number,
): { left: number; top: number; flipX: boolean; flipY: boolean } {
  const flipX = x + CARD_OFFSET.x + CARD_ROOM.x > w;
  const flipY = y + CARD_OFFSET.y + CARD_ROOM.y > h;
  return {
    left: flipX ? x - CARD_OFFSET.x : x + CARD_OFFSET.x,
    top: flipY ? y - CARD_OFFSET.y : y + CARD_OFFSET.y,
    flipX,
    flipY,
  };
}

/** Is the event's target the map's input surface (not a panel)? */
function overMap(target: EventTarget | null): boolean {
  return target instanceof Element && target.classList.contains("input-surface");
}

function Readout({ node }: { node: NodeRef }) {
  return (
    <>
      <span className="hover-name">{node.name}</span>
      <span className="hover-kind">{kindLabel(node.kind)}</span>
      {node.path && <span className="hover-path">{node.path}</span>}
    </>
  );
}

/** Overlay layout: the card that follows the pointer. */
export function HoverCard({ store = atlasStore }: { store?: AtlasStore }) {
  const hover = useHover(store);
  const card = useRef<HTMLDivElement>(null);
  // Over the map with no button held.
  const [free, setFree] = useState(false);

  useEffect(() => {
    const place = (e: PointerEvent) => {
      const ok = overMap(e.target) && e.buttons === 0;
      setFree(ok);
      const el = card.current;
      if (!el || !ok) return;
      const p = cardPosition(e.clientX, e.clientY, window.innerWidth, window.innerHeight);
      el.style.left = `${p.left}px`;
      el.style.top = `${p.top}px`;
      el.style.transform = `translate(${p.flipX ? "-100%" : "0"}, ${p.flipY ? "-100%" : "0"})`;
    };
    const down = () => setFree(false);
    const out = (e: PointerEvent) => {
      if (e.relatedTarget === null) setFree(false);
    };
    window.addEventListener("pointermove", place);
    window.addEventListener("pointerdown", down);
    window.addEventListener("pointerup", place);
    window.addEventListener("pointerout", out);
    return () => {
      window.removeEventListener("pointermove", place);
      window.removeEventListener("pointerdown", down);
      window.removeEventListener("pointerup", place);
      window.removeEventListener("pointerout", out);
    };
  }, []);

  const shown = hover !== null && free;
  return (
    <div
      ref={card}
      className="hover-card"
      role="status"
      aria-live="off"
      data-testid="hover-card"
      style={{ pointerEvents: "none" }}
      hidden={!shown}
    >
      {hover && <Readout node={hover} />}
    </div>
  );
}

/** Docked layout: the same text as one line. */
export function HoverLine({ store = atlasStore }: { store?: AtlasStore }) {
  const hover = useHover(store);
  return (
    <div className="hover-line" role="status" aria-live="off" data-testid="hover-line">
      {hover ? <Readout node={hover} /> : <span className="quiet">Point at the map</span>}
    </div>
  );
}
