// The inspector frame (SDD 17.1): right side, 420 px by default, resizable
// by its left edge, collapsible. Keyboard: the handle takes the arrow keys,
// Home and End; Enter or Space on it, and the button, collapse and expand.
//
// Docked layout (#128): the frame fills its own webview, whose width Rust
// sets, so it draws no width of its own and a drag measures from where it
// started (the webview moves under the pointer while it is dragged).

import { useEffect, useId, useRef, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { MIN_WIDTH, maxWidth, widthAfterKey, widthFromDrag, widthFromPointer } from "./inspectorSize";

interface Props {
  /** The width to draw, already clamped. */
  width: number;
  windowWidth: number;
  collapsed: boolean;
  onWidth: (px: number) => void;
  onCollapsed: (collapsed: boolean) => void;
  /** Docked layout: fill the column; a drag is measured in screen pixels. */
  docked?: boolean;
  children?: ReactNode;
}

export function InspectorFrame({
  width,
  windowWidth,
  collapsed,
  onWidth,
  onCollapsed,
  docked = false,
  children,
}: Props) {
  const bodyId = useId();
  const dragging = useRef(false);
  // Docked: the pointer's screen x and the width when the drag started.
  const start = useRef({ x: 0, width: 0 });
  const toggle = useRef<HTMLButtonElement>(null);
  // The collapsed state the last effect run saw. Collapsing swaps the tree:
  // keep keyboard focus on the button that now offers the opposite action.
  // Compared with the previous value, so a second run with the same value
  // (React StrictMode in the dev build) moves nothing (#487).
  const seen = useRef(collapsed);
  useEffect(() => {
    if (seen.current !== collapsed) toggle.current?.focus();
    seen.current = collapsed;
  }, [collapsed]);

  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    dragging.current = true;
    start.current = { x: e.screenX, width };
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // The pointer is already gone.
    }
    e.preventDefault();
  };
  const move = (e: PointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    onWidth(
      docked
        ? widthFromDrag(start.current.width, start.current.x, e.screenX, windowWidth)
        : widthFromPointer(e.clientX, windowWidth),
    );
  };
  const end = () => {
    dragging.current = false;
  };
  const key = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      onCollapsed(true);
      return;
    }
    const next = widthAfterKey(e.key, e.shiftKey, width, windowWidth);
    if (next === null) return;
    e.preventDefault();
    onWidth(next);
  };

  if (collapsed) {
    return (
      <aside className="region region-inspector is-collapsed" data-region="inspector" data-panel aria-label="Inspector">
        <button
          ref={toggle}
          type="button"
          className="inspector-toggle"
          aria-expanded="false"
          aria-label="Expand inspector"
          onClick={() => onCollapsed(false)}
        >
          <span aria-hidden="true">‹</span>
        </button>
      </aside>
    );
  }

  return (
    <aside
      className="region region-inspector"
      data-region="inspector"
      data-panel
      aria-label="Inspector"
      style={docked ? undefined : { width }}
    >
      <div
        className="inspector-handle"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize inspector"
        aria-valuemin={MIN_WIDTH}
        aria-valuemax={maxWidth(windowWidth)}
        aria-valuenow={width}
        tabIndex={0}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={end}
        onPointerCancel={end}
        onLostPointerCapture={end}
        onKeyDown={key}
      />
      <button
        ref={toggle}
        type="button"
        className="inspector-toggle"
        aria-expanded="true"
        aria-controls={bodyId}
        aria-label="Collapse inspector"
        onClick={() => onCollapsed(true)}
      >
        <span aria-hidden="true">›</span>
      </button>
      <div id={bodyId} className="inspector-body">
        {children}
      </div>
    </aside>
  );
}
