// The five regions of the window layout (SDD 17.1) as empty containers.
// Each is one painted panel that takes its own pointer events and renders
// its children; later stories fill them. Search and Ask are not here: they
// belong to M2 and M4 (an absent region, not an empty box).

import type { ReactNode } from "react";
import { IdentityContent } from "./identity/IdentityContent";
import "./identity/identity.css";

interface Slot {
  children?: ReactNode;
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
export function ToolRail({ children, panel }: Slot & { panel?: ReactNode }) {
  return (
    <>
      <nav className="region region-rail" data-region="rail" data-panel aria-label="Tool rail">
        {children}
      </nav>
      {panel != null && (
        <section className="region region-tool-panel" data-region="tool-panel" data-panel aria-label="Tool panel">
          {panel}
        </section>
      )}
    </>
  );
}

/** Bottom left: minimap and legend (#136). */
export function MapCorner({ children }: Slot) {
  return (
    <section className="region region-corner" data-region="map-corner" data-panel aria-label="Minimap and legend">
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
