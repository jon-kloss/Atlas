// The five regions of the window layout (SDD 17.1) as empty containers.
// Each is one painted panel that takes its own pointer events and renders
// its children; later stories fill them. Search arrived with #466; Ask
// belongs to M4 (an absent region, not an empty box).

import { useEffect, useRef, type ReactNode } from "react";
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
  return (
    <>
      <nav className="region region-rail" data-region="rail" data-panel aria-label="Tool rail">
        {children}
      </nav>
      {panel != null && (
        <ToolPanel onEscape={onEscape}>{panel}</ToolPanel>
      )}
    </>
  );
}

function ToolPanel({ children, onEscape }: Slot & { onEscape?: () => void }) {
  const ref = useScrollCue<HTMLElement>();
  return (
    <section
      ref={ref}
      className="region region-tool-panel"
      data-region="tool-panel"
      data-panel
      aria-label="Tool panel"
      onKeyDown={(e) => {
        // Esc with the focus inside the panel closes it (#549), unless
        // something nearer (a field's own Esc) already took the key.
        if (e.key !== "Escape" || e.defaultPrevented || !onEscape) return;
        e.preventDefault();
        e.stopPropagation();
        onEscape();
      }}
    >
      {children}
    </section>
  );
}

/** Top centre: the search and command box (#466). Wider while its list is open. */
export function SearchRegion({ children, open, place }: Slot & { open: boolean; place?: { left: number; width: number } }) {
  return (
    <div
      className={`region region-search${open ? " is-open" : ""}`}
      style={place}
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
