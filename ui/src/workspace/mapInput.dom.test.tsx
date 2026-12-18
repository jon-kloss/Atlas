import { afterEach, expect, test, vi } from "vitest";
import { attachMapInput } from "./mapInput";

let events: AbortController;
afterEach(() => events.abort());

function setup() {
  const canvas = document.createElement("canvas");
  events = new AbortController();
  const map = {
    focus: vi.fn(), dragging: vi.fn(), hover: vi.fn(), pan: vi.fn(), zoom: vi.fn(),
    tilt: vi.fn(), rotate: vi.fn(), click: vi.fn(), fit: vi.fn(), navigate: vi.fn(),
  };
  attachMapInput(canvas, events.signal, map);

  function finger(type: string, id: number, x: number, y = 10) {
    canvas.dispatchEvent(new PointerEvent(type, {
      pointerType: "touch", pointerId: id, clientX: x, clientY: y,
    }));
  }
  return { canvas, map, finger };
}

test("side buttons navigate and right drag rotates or tilts independently", () => {
  const { canvas, map } = setup();
  for (const [button, shiftKey] of [[3, false], [4, false], [2, false], [2, true]] as const) {
    const init = { pointerType: "mouse", button, shiftKey };
    canvas.dispatchEvent(new PointerEvent("pointerdown", init));
    canvas.dispatchEvent(new PointerEvent("pointermove", { ...init, clientX: 15, clientY: 12 }));
    canvas.dispatchEvent(new PointerEvent("pointerup", init));
  }
  expect(map.navigate.mock.calls).toEqual([[-1], [1]]);
  expect(map.rotate.mock.calls).toEqual([[-0.1]]);
  expect(map.tilt.mock.calls).toEqual([[12]]);
  expect(map.click).not.toHaveBeenCalled();
});

test("trackpad scroll pans, pinch and wheel zoom", () => {
  const { canvas, map } = setup();
  canvas.dispatchEvent(new WheelEvent("wheel", { deltaX: 2, deltaY: 3 }));
  expect(map.pan).toHaveBeenCalledWith(-2, -3);
  const pinch = new WheelEvent("wheel", { deltaY: -3 });
  Object.defineProperty(pinch, "ctrlKey", { value: true });
  canvas.dispatchEvent(pinch);
  canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: 100 }));
  expect(map.zoom.mock.calls[0][0]).toBeGreaterThan(1);
  expect(map.zoom.mock.calls[1][0]).toBeLessThan(1);
});

test("touch zoom uses the midpoint and keeps the drag active until the final finger lifts", () => {
  const { map, finger } = setup();
  finger("pointerdown", 1, 10);
  finger("pointerdown", 2, 50);
  finger("pointermove", 2, 70);
  expect(map.zoom).toHaveBeenCalledWith(1.5, 40, 10);
  finger("pointerup", 2, 70);
  finger("lostpointercapture", 2, 70);
  expect(map.dragging).not.toHaveBeenCalledWith(false);
  finger("pointercancel", 1, 10);
  expect(map.dragging).toHaveBeenLastCalledWith(false);
  expect(map.click).not.toHaveBeenCalled();
});

test("double tap zooms once, two fingers go up and three fit", () => {
  const { canvas, map, finger } = setup();
  for (const n of [1, 1, 2, 3]) {
    for (let i = 1; i <= n; i++) finger("pointerdown", i, i * 10);
    for (let i = 1; i <= n; i++) finger("pointerup", i, i * 10);
    if (n === 1 && map.click.mock.calls.length === 2) canvas.dispatchEvent(new MouseEvent("dblclick"));
  }
  expect(map.click.mock.calls.map(([, double]) => double)).toEqual([false, true]);
  expect(map.zoom.mock.calls).toEqual([[0.5]]);
  expect(map.fit).toHaveBeenCalledTimes(1);
});
