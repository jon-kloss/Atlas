// The five regions of the window layout (SDD 17.1) as empty containers.
// Each is one painted panel that takes its own pointer events and renders
// its children; later stories fill them. Search arrived with #466; Ask
// belongs to M4 (an absent region, not an empty box).

import { useEffect, useRef, type KeyboardEvent, type ReactNode } from "react";
import { IdentityContent } from "./identity/IdentityContent";
import "./identity/identity.css";

interface Slot {
  children?: ReactNode;
}

/**
 * Marks a scrolling card with data-more-above and data-more-below while
 * content lies beyond that edge (#522), for the shadow cue in layout.css.
 */
export function useScrollCue<T extends HTMLElement>() {
  const ref = useRef<T>(null);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const update = () => {
      el.dataset.moreAbove = String(el.scrollTop > 1);
      el.dataset.moreBelow = String(el.scrollTop + el.clientHeight < el.scrollHeight - 1);
    };
    update();
    el.addEventListener("scroll", update, { passive: true });
    const resize = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    resize?.observe(el);
    const mutations = new MutationObserver(update);
    mutations.observe(el, { childList: true, subtree: true, characterData: true });
    return () => {
      el.removeEventListener("scroll", update);
      resize?.disconnect();
      mutations.disconnect();
    };
  }, []);
  return ref;
}

/** Top left (#130). */
export function IdentityBar({ children }: Slot) {
  return (
    <header className="region region-identity" data-region="identity" data-panel aria-label="Identity bar">
      {children ?? <IdentityContent />}
    </header>
  );
}

/**
 * Left edge. The rail itself is always visible; `panel` is the one open
 * tool's panel, drawn beside it (#135).
 */
export function ToolRail({ children, panel, onEscape }: Slot & { panel?: ReactNode; onEscape?: () => void }) {
  const closeOnEscape = (e: KeyboardEvent) => {
    // Esc with the focus inside the panel, or on the rail beside an open
    // panel, closes it (#549, #577), unless something nearer took the key.
    if (e.key !== "Escape" || e.defaultPrevented || !onEscape) return;
    // Another rail button (Lenses, say) is not this panel's: leave the key and the focus alone (#606).
    const t = e.target as HTMLElement;
    if (t.matches?.("button.rail-tool") && t.getAttribute("aria-expanded") !== "true") return;
    e.preventDefault();
    e.stopPropagation();
    onEscape();
  };
  return (
    <>
      <nav className="region region-rail" data-region="rail" data-panel aria-label="Tool rail" onKeyDown={panel != null ? closeOnEscape : undefined}>
        {children}
      </nav>
      {panel != null && (
        <ToolPanel onKeyDown={closeOnEscape}>{panel}</ToolPanel>
      )}
    </>
  );
}

function ToolPanel({ children, onKeyDown }: Slot & { onKeyDown: (e: KeyboardEvent) => void }) {
  const ref = useScrollCue<HTMLElement>();
  return (
    <section
      ref={ref}
      className="region region-tool-panel"
      data-region="tool-panel"
      data-panel
      aria-label="Tool panel"
      onKeyDown={onKeyDown}
    >
      {children}
    </section>
  );
}

/** Top centre: the search and command box (#466). Wider while its list is open. */
export function SearchRegion({
  children,
  open,
  place,
  listBottom = null,
}: Slot & { open: boolean; place?: { left: number; width: number }; listBottom?: number | null }) {
  // The open list stops above the map corner when it is under the box (#521).
  const style = { ...place, ...(listBottom != null ? { "--search-list-bottom": `${listBottom}px` } : {}) } as React.CSSProperties;
  return (
    <div
      className={`region region-search${open ? " is-open" : ""}`}
      style={style}
      data-region="search"
      data-panel
      role="search"
      aria-label="Search"
    >
      {children}
    </div>
  );
}

/** Bottom left: minimap and legend (#136). */
export function MapCorner({ children }: Slot) {
  const ref = useScrollCue<HTMLElement>();
  return (
    <section ref={ref} className="region region-corner" data-region="map-corner" data-panel aria-label="Minimap and legend">
      {children}
    </section>
  );
}

/** Bottom right (#138). */
export function StatusArea({ children }: Slot) {
  return (
    <footer className="region region-status" data-region="status" data-panel aria-label="Status">
      {children}
    </footer>
  );
}
