// The minimap (#134, SDD 10, 17.1): the whole city from above,
// with the current view drawn as a frame (the minimap keeps one fixed orientation). Drag the frame to move; a press
// outside it recentres there. It is layout data (district or region
// rectangles), not the scene, so it may cross to the web layer (SDD 18.8).

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type RectsFrame } from "../../api/client";
import { useActiveTheme, useCamera, useHighlight, useLayoutGeneration, useRepo } from "../../state/selectors";
import { PALETTE_SIZE, drawCity, drawMarks, drawView, resolvePalette, type Palette } from "./draw";
import {
  clipFrame,
  dragCentre,
  fitTransform,
  inPolygon,
  miniToWorld,
  nudge,
  perFrame,
  type Arrow,
  type Bounds,
  type Vec,
} from "./geometry";
import { ResetRotation } from "./ResetRotation";
import { MINIMAP } from "./strings";
import "./minimap.css";

const ARROWS: readonly string[] = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"];

/** Size of the canvas in CSS pixels, from its box. */
function useBoxSize(ref: React.RefObject<HTMLElement | null>): { width: number; height: number } {
  const [size, setSize] = useState({ width: 216, height: 104 });
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) {
        setSize((s) => (s.width === r.width && s.height === r.height ? s : { width: r.width, height: r.height }));
      }
    };
    read();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, [ref]);
  return size;
}

/** The city's outline, fetched again when the layout changes. */
function useRects(): RectsFrame | null {
  const generation = useLayoutGeneration();
  const repo = useRepo();
  const open = repo != null;
  const [rects, setRects] = useState<RectsFrame | null>(null);
  useEffect(() => {
    if (!open) {
      setRects(null);
      return;
    }
    let current = true;
    api
      .getMinimap()
      .then((r) => current && setRects(r))
      .catch((e: unknown) => {
        // `noRepository` before the first layout exists: the next
        // `layoutChanged` asks again.
        if (current) setRects(null);
        const code = (e as { error?: { code?: string } }).error?.code;
        if (code !== "noRepository") console.error("atlas: could not get the minimap", e);
      });
    return () => {
      current = false;
    };
  }, [generation, open]);
  return rects;
}

/**
 * The highlight marks (#348): fetched when `highlight.generation` (or the
 * layout) moves, dropped when nothing is lit.
 */
function useMarks(): RectsFrame | null {
  const generation = useHighlight()?.generation ?? null;
  const layout = useLayoutGeneration();
  const open = useRepo() != null;
  const [marks, setMarks] = useState<RectsFrame | null>(null);
  useEffect(() => {
    if (!open || generation == null) {
      setMarks(null);
      return;
    }
    let current = true;
    api
      .getHighlightMarks()
      .then((m) => current && setMarks(m))
      .catch((e: unknown) => {
        // `notFound`: the set was cleared while the request was out; the
        // `highlightChanged` that says so follows.
        if (current) setMarks(null);
        const code = (e as { error?: { code?: string } }).error?.code;
        if (code !== "notFound" && code !== "noRepository") console.error("atlas: could not get the highlight marks", e);
      });
    return () => {
      current = false;
    };
  }, [generation, layout, open]);
  return marks;
}

export function Minimap() {
  const rects = useRects();
  const marks = useMarks();
  const summary = useCamera();
  // Rust sends a number that is not finite as null: such a view draws nothing.
  const camera = useMemo(
    () => ({
      centre: [summary.centre[0] ?? 0, summary.centre[1] ?? 0] as Vec,
      frame: summary.frame.map(([x, y]) => [x ?? NaN, y ?? NaN] as Vec),
    }),
    [summary.centre, summary.frame],
  );
  const theme = useActiveTheme();
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const city = useRef<HTMLCanvasElement | null>(null);
  const [palette, setPalette] = useState<Palette | null>(null);
  const { width, height } = useBoxSize(box);
  const dpr = typeof window === "undefined" ? 1 : Math.max(1, window.devicePixelRatio || 1);

  const bounds: Bounds = rects?.meta.bounds ?? [0, 0, 0, 0];
  const fit = useMemo(() => fitTransform(bounds, width, height), [bounds[0], bounds[1], bounds[2], bounds[3], width, height]);
  // A tilted camera can see to the horizon: cut the frame to the city and a
  // margin of a quarter of its size.
  const poly = useMemo(() => {
    const margin = Math.max(bounds[2] - bounds[0], bounds[3] - bounds[1]) / 4;
    return rects ? clipFrame(camera.frame, bounds, margin) : [];
  }, [rects, camera.frame]); // eslint-disable-line react-hooks/exhaustive-deps

  // The colours, resolved once per theme (after the theme's tokens apply).
  useEffect(() => {
    if (box.current) setPalette(resolvePalette(box.current, PALETTE_SIZE));
  }, [theme]);

  // Layer one: the rectangles and the highlight marks over them, only when
  // they, the size or the theme change.
  useEffect(() => {
    const layer = (city.current ??= document.createElement("canvas"));
    layer.width = Math.round(width * dpr);
    layer.height = Math.round(height * dpr);
    const ctx = layer.getContext("2d");
    if (ctx && rects && palette) {
      drawCity(ctx, rects, fit, palette, dpr, width, height, marks != null);
      if (marks) drawMarks(ctx, marks, fit, palette, dpr);
    } else ctx?.clearRect(0, 0, layer.width, layer.height);
  }, [rects, marks, palette, fit, width, height, dpr]);

  // Layer two: the view frame, on each camera event.
  useEffect(() => {
    const el = canvas.current;
    const ctx = el?.getContext("2d");
    if (!el || !ctx) return;
    el.width = Math.round(width * dpr);
    el.height = Math.round(height * dpr);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, el.width, el.height);
    if (city.current) ctx.drawImage(city.current, 0, 0);
    if (rects && palette) drawView(ctx, poly, camera.centre, fit, palette, dpr);
  }, [rects, marks, palette, fit, poly, camera.centre, width, height, dpr]);

  // Moves go out at most once per animation frame; the last always does.
  const send = useMemo(
    () =>
      perFrame<[number, number]>(
        (centre) => {
          api.panTo(centre).catch((e: unknown) => {
            console.error("atlas: could not move the view", e);
          });
        },
        (run) => requestAnimationFrame(run),
      ),
    [],
  );

  const drag = useRef<{ grab: Vec; pointer: number } | null>(null);

  const world = useCallback(
    (e: { clientX: number; clientY: number }): Vec => {
      const r = canvas.current?.getBoundingClientRect();
      return miniToWorld(fit, [e.clientX - (r?.left ?? 0), e.clientY - (r?.top ?? 0)]);
    },
    [fit],
  );

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!rects || e.button !== 0) return;
    const at = world(e);
    // Inside the frame: grab it where it is. Outside: the centre jumps to the pointer.
    const grab: Vec = inPolygon(poly, at) ? [at[0] - camera.centre[0], at[1] - camera.centre[1]] : [0, 0];
    drag.current = { grab, pointer: e.pointerId };
    e.currentTarget.setPointerCapture?.(e.pointerId);
    send(dragCentre(bounds, at, grab));
  };
  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    const d = drag.current;
    if (!rects || !d || d.pointer !== e.pointerId) return;
    send(dragCentre(bounds, world(e), d.grab));
  };
  const endDrag = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (drag.current?.pointer === e.pointerId) drag.current = null;
  };
  const onKeyDown = (e: React.KeyboardEvent<HTMLCanvasElement>) => {
    if (!rects || !ARROWS.includes(e.key) || e.ctrlKey || e.metaKey || e.altKey) return;
    e.preventDefault();
    e.stopPropagation();
    send(nudge(bounds, camera.centre, e.key as Arrow, e.shiftKey));
  };

  return (
    <div className="minimap" ref={box} data-testid="minimap">
      <canvas
        ref={canvas}
        className="minimap-canvas"
        role="img"
        aria-label={MINIMAP.label}
        aria-describedby="minimap-hint"
        // Arrow keys move the view only when there is a city (SDD 9 asks for
        // the drag; the keys are an addition). With none, there is no stop (#587).
        tabIndex={rects ? 0 : -1}
        style={{ width: "100%", height: "100%" }}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onKeyDown={onKeyDown}
      />
      <span id="minimap-hint" className="minimap-hint">
        {MINIMAP.hint}
      </span>
      {!rects && <span className="minimap-empty">{MINIMAP.empty}</span>}
      <ResetRotation />
    </div>
  );
}
