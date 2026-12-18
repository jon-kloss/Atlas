import { classifyWheel, Gestures, WebKitGesture, type Gesture } from "../input/gesture";
import { BUTTON_BACK, BUTTON_FORWARD } from "../input/message";

interface MapActions {
  focus(): void;
  dragging(active: boolean): void;
  hover(e?: PointerEvent): void;
  pan(dx: number, dy: number): void;
  zoom(factor: number, x?: number, y?: number): void;
  rotate(radians: number): void;
  tilt(pixels: number): void;
  click(e: MouseEvent, double: boolean): void;
  fit(): void;
  navigate(delta: -1 | 1): void;
}

/** Translate canvas input to camera actions. Pan and zoom use canvas CSS pixels. */
export function attachMapInput(canvas: HTMLElement, signal: AbortSignal, map: MapActions) {
  const touch = new Gestures();
  const webkit = new WebKitGesture();
  let mouse: { id: number; button: number; x: number; y: number; tilt: boolean; moved: boolean } | undefined;
  let lastTouch = false;
  let hoverFrame = 0;
  const cancelHover = () => cancelAnimationFrame(hoverFrame);
  signal.addEventListener("abort", cancelHover, { once: true });

  function begin() {
    cancelHover();
    map.focus();
  }
  function gesture(g: Gesture | null) {
    if (!g) return;
    switch (g.kind) {
      case "gesturePan": return map.pan(g.dx, g.dy);
      case "gestureTilt": return map.tilt(g.dy);
      case "gestureTwist": return map.rotate(-g.radians);
      case "gesturePinch": {
        const rect = canvas.getBoundingClientRect();
        const x = Number.isFinite(g.x) ? g.x - rect.left : rect.width / 2;
        const y = Number.isFinite(g.y) ? g.y - rect.top : rect.height / 2;
        map.zoom(g.scale, x, y);
        break;
      }
    }
  }

  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    const kind = classifyWheel(e);
    if (webkit.dropsWheel(e.timeStamp, kind)) return;
    begin();
    const delta = e.deltaY || e.deltaX;
    if (kind === "pan") {
      if (e.shiftKey) map.tilt(delta);
      else map.pan(-e.deltaX, -e.deltaY);
      return;
    }
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? canvas.clientHeight : 1;
    const step = -delta * unit * (kind === "pinch" ? 0.01 : 0.0017);
    map.zoom(Math.exp(Math.max(-0.6, Math.min(0.6, step))), e.offsetX, e.offsetY);
  }, { passive: false, signal });

  // WKWebView reports trackpad pinch and twist through gesture events.
  function trackpad(e: Event) {
    e.preventDefault();
    if (e.type === "gesturestart") {
      begin();
      webkit.start(e.timeStamp);
      return;
    }
    if (!touch.count) {
      const { clientX, clientY, scale, rotation } = e as MouseEvent & { scale: number; rotation: number };
      gesture(webkit.change(e.timeStamp, clientX, clientY, scale, rotation));
    }
    if (e.type === "gestureend") webkit.end();
  }
  for (const name of ["gesturestart", "gesturechange", "gestureend"])
    canvas.addEventListener(name, trackpad, { passive: false, signal });

  const side = (e: MouseEvent) => e.button === BUTTON_BACK || e.button === BUTTON_FORWARD;
  const blockHistory = (e: MouseEvent) => { if (side(e)) e.preventDefault(); };
  window.addEventListener("mouseup", blockHistory, { signal });
  window.addEventListener("auxclick", blockHistory, { signal });
  canvas.addEventListener("contextmenu", (e) => e.preventDefault(), { signal });
  canvas.addEventListener("pointerdown", (e) => {
    if (side(e)) {
      e.preventDefault();
      map.navigate(e.button === BUTTON_BACK ? -1 : 1);
      return;
    }
    if (e.button > 2 || mouse || (touch.count && e.pointerType !== "touch")) return;
    if (e.isTrusted) {
      try {
        canvas.setPointerCapture(e.pointerId);
      } catch {
        return; // The pointer is already gone.
      }
    }
    begin();
    lastTouch = e.pointerType === "touch";
    if (lastTouch) {
      touch.down(e.timeStamp, e.pointerId, e.clientX, e.clientY);
    } else {
      if (e.button === 1) e.preventDefault();
      mouse = { id: e.pointerId, button: e.button, x: e.clientX, y: e.clientY, tilt: e.shiftKey, moved: false };
    }
    map.dragging(true);
  }, { signal });
  canvas.addEventListener("pointermove", (e) => {
    if (e.pointerType === "touch") {
      gesture(touch.move(e.timeStamp, e.pointerId, e.clientX, e.clientY));
    } else if (mouse) {
      if (e.pointerId !== mouse.id) return;
      const dx = e.clientX - mouse.x, dy = e.clientY - mouse.y;
      if (!mouse.moved && Math.abs(dx) + Math.abs(dy) < 4) return;
      mouse.moved = true;
      mouse.x = e.clientX;
      mouse.y = e.clientY;
      if (mouse.button !== 2) map.pan(dx, dy);
      else if (mouse.tilt) map.tilt(dy);
      else map.rotate(-dx / 150);
    } else if (!touch.count) {
      cancelHover();
      hoverFrame = requestAnimationFrame(() => map.hover(e));
    }
  }, { signal });
  canvas.addEventListener("pointerleave", () => {
    cancelHover();
    map.hover();
  }, { signal });

  function finish(e: PointerEvent) {
    const up = e.type === "pointerup";
    if (e.pointerType === "touch" && touch.count) {
      const g = up ? touch.up(e.timeStamp, e.pointerId, e.clientX, e.clientY) : touch.cancel(e.pointerId);
      if (touch.count) return;
      map.dragging(false);
      if (g?.kind !== "tap") return;
      if (g.fingers === 1) map.click(e, g.double);
      else if (g.fingers === 2) map.zoom(0.5);
      else if (g.fingers === 3) map.fit();
    } else if (mouse && e.pointerId === mouse.id) {
      const click = up && !mouse.moved && e.button === mouse.button;
      mouse = undefined;
      map.dragging(false);
      if (click && e.button === 0) map.click(e, false);
      if (click && e.button === 1) map.fit();
    }
  }
  canvas.addEventListener("pointercancel", finish, { signal });
  canvas.addEventListener("lostpointercapture", finish, { signal });
  canvas.addEventListener("pointerup", finish, { signal });
  canvas.addEventListener("dblclick", (e) => {
    // The recogniser already handled a double tap.
    if (!lastTouch && e.button === 0) map.click(e, true);
  }, { signal });
}
