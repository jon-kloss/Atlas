// The window layout (SDD 17, 17.1): the map fills the window and every panel
// floats over it. One arrangement that adapts by collapsing panels, never by
// rearranging them. Overlay layout only; the docked arrangement of the same
// components is `docked/Docked.tsx` (#128).
//
// The input surface comes first so every region sits above it. The regions
// live in a container that takes no pointer events itself, so input between
// panels reaches the surface and, through it, the map (SDD 18.8).

import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "../api/client";
import { InputSurface } from "../input/InputSurface";
import { closeTool, setLayout } from "../state/store";
import { useLayoutState, useOpenTool, useRepo, useSearchOpen } from "../state/selectors";
import { SearchBox, SearchKey } from "../search/SearchBox";
import { listBottom, searchPlace } from "../search/model";
import { FirstLaunch } from "./first/FirstLaunch";
import { Inspector } from "../inspector/Inspector";
import { HoverCard } from "./HoverCard";
import { Legend } from "./legend/Legend";
import { OpenToolPanel, RailButtons } from "./rail/ToolRail";
import { InspectorFrame } from "./InspectorFrame";
import { Minimap } from "./minimap/Minimap";
import { IdentityBar, MapCorner, SearchRegion, ToolRail } from "./Regions";
import { StatusRegion } from "./status/StatusArea";
import {
  clampWidth,
  createFrameSender,
  mapInsets,
  overlaysMap,
  sameInsets,
  type Insets,
} from "./inspectorSize";
import "./layout.css";

function subscribeResize(notify: () => void): () => void {
  window.addEventListener("resize", notify);
  return () => window.removeEventListener("resize", notify);
}
const innerWidth = () => window.innerWidth;

/** The window's width in CSS pixels. */
export function useWindowWidth(): number {
  return useSyncExternalStore(subscribeResize, innerWidth, () => 1280);
}

/**
 * Tells Rust how much of the window the panels cover. One command per
 * animation frame at most while the inspector is dragged, and the last value
 * always goes out.
 */
export function useMapInsets(insets: Insets): void {
  const { right, left, top, bottom } = insets;
  // One sender for the page's life: coalescing and the "same as last sent"
  // check only work inside one sender. A frame still pending at unmount is
  // harmless (it sends the last value).
  const sender = useRef<((v: Insets) => void) | null>(null);
  sender.current ??= createFrameSender<Insets>(
    (value) => {
      void api.setMapInsets(value).catch((e: unknown) => {
        console.error("atlas: could not send the map insets", e);
      });
    },
    sameInsets,
    (run) => requestAnimationFrame(run),
  );
  useEffect(() => {
    sender.current?.({ left, top, right, bottom });
  }, [left, top, right, bottom]);
}

/** The gap between regions, CSS pixels (`--region-gap` in layout.css). */
const REGION_GAP = 12;
/** The collapsed inspector's toggle, CSS pixels (layout.css). */
const COLLAPSED_INSPECTOR = 36;
/** The open tool panel's right edge, CSS pixels: 2 gaps, the rail (72) and the panel (320) (layout.css). */
const TOOL_PANEL_RIGHT = REGION_GAP * 2 + 72 + 320;

/** The identity bar's right edge, followed as its breadcrumb grows and shrinks. */
function useIdentityRight(): number {
  const [right, setRight] = useState(0);
  useLayoutEffect(() => {
    const el = document.querySelector('[data-region="identity"]');
    if (!el) return;
    const read = () => setRight(el.getBoundingClientRect().right);
    read();
    if (typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(read);
    watch.observe(el);
    return () => watch.disconnect();
  }, []);
  return right;
}

/** The map corner's box (minimap and legend), followed as it changes size (#521). */
function useCornerRect(): { top: number; left: number; right: number } | null {
  const [rect, setRect] = useState<{ top: number; left: number; right: number } | null>(null);
  useLayoutEffect(() => {
    const el = document.querySelector('[data-region="map-corner"]');
    if (!el) return;
    const read = () => {
      const r = el.getBoundingClientRect();
      setRect((old) => (old && old.top === r.top && old.left === r.left && old.right === r.right ? old : { top: r.top, left: r.left, right: r.right }));
    };
    read();
    window.addEventListener("resize", read);
    const watch = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(read);
    watch?.observe(el);
    return () => {
      window.removeEventListener("resize", read);
      watch?.disconnect();
    };
  }, []);
  return rect;
}

export function Layout() {
  const windowWidth = useWindowWidth();
  const { inspectorWidth, inspectorCollapsed } = useLayoutState();
  const openTool = useOpenTool();
  const searchOpen = useSearchOpen();
  // Nothing to search before a repository is open: first launch shows the
  // drop target alone (SDD 17.3).
  const hasRepo = useRepo() != null;
  const identityRight = useIdentityRight();
  const corner = useCornerRect();
  const width = clampWidth(inspectorWidth, windowWidth);
  useMapInsets(mapInsets(windowWidth, inspectorWidth, inspectorCollapsed));
  const place = searchPlace(
    windowWidth,
    identityRight,
    inspectorCollapsed ? COLLAPSED_INSPECTOR : width,
    REGION_GAP,
    searchOpen,
    openTool != null ? TOOL_PANEL_RIGHT : 0,
  );

  return (
    <main
      className={`overlay window-layout${overlaysMap(windowWidth) ? " inspector-overlays" : ""}`}
      style={{ "--inspector-width": `${inspectorCollapsed ? 0 : width}px` } as React.CSSProperties}
    >
      {/* Input outside the panels goes to the map (#12). */}
      <InputSurface />
      <div className="regions">
        <IdentityBar />
        {hasRepo && (
          <SearchRegion
            open={searchOpen}
            place={place}
            listBottom={listBottom(place, corner, REGION_GAP)}
          >
            <SearchBox />
          </SearchRegion>
        )}
        <ToolRail panel={openTool != null ? <OpenToolPanel /> : undefined} onEscape={closeTool}>
          <RailButtons />
        </ToolRail>
        <MapCorner>
          <Minimap />
          <Legend />
        </MapCorner>
        <InspectorFrame
          width={width}
          windowWidth={windowWidth}
          collapsed={inspectorCollapsed}
          onWidth={(px) => setLayout({ inspectorWidth: px })}
          onCollapsed={(collapsed) => setLayout({ inspectorCollapsed: collapsed })}
        >
          <Inspector />
        </InspectorFrame>
        <StatusRegion />
        <FirstLaunch />
      </div>
      {/* What is under the pointer (#131); takes no pointer events. */}
      <HoverCard />
      {hasRepo && <SearchKey />}
    </main>
  );
}
