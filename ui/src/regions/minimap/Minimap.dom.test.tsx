import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { RectsFrame } from "../../api/client";
import { EMPTY_SNAPSHOT } from "../../state/reduce";
import { atlasStore } from "../../state/store";
import { mockRects } from "../../api/mock/minimap";
import { mockMarks } from "../../api/mock/highlight";
import { HIGHLIGHT_NODES } from "../../api/mock/fixture";

const fake = vi.hoisted(() => ({
  getMinimap: vi.fn(),
  getHighlightMarks: vi.fn(),
  panTo: vi.fn(),
  setHeading: vi.fn(),
}));
vi.mock("../../api/client", () => ({ api: fake }));
// The drawing itself is not asserted; what is drawn when is.
const drawn = vi.hoisted(() => ({ city: [] as boolean[], marks: [] as number[] }));
vi.mock("./draw", async (importOriginal) => {
  const real = await importOriginal<typeof import("./draw")>();
  return {
    ...real,
    drawCity: (...args: Parameters<typeof real.drawCity>) => {
      drawn.city.push(args[7] ?? false);
      real.drawCity(...args);
    },
    drawMarks: (...args: Parameters<typeof real.drawMarks>) => {
      drawn.marks.push(args[1].meta.generation);
      real.drawMarks(...args);
    },
  };
});

import { Minimap } from "./Minimap";

// The fit for the 216 by 104 box of a 900 by 600 city with 4 px around: 0.16 px a cell,
// the world origin at the middle of the box.
const SCALE = 0.16;
const px = (x: number, y: number): [number, number] => [108 + x * SCALE, 52 - y * SCALE];

let frames: (() => void)[] = [];
let clears = 0;

function setCamera(centre: [number, number], half = 100, heading = 0) {
  const [x, y] = centre;
  act(() => {
    atlasStore.setState((s) => ({
      mirror: {
        ...s.mirror!,
        camera: {
          centre,
          heading,
          tilt: 0,
          frame: [[x - half, y - half], [x + half, y - half], [x + half, y + half], [x - half, y + half]],
        },
      },
    }));
  });
}

function setMirror(over: Partial<typeof EMPTY_SNAPSHOT>) {
  act(() => {
    atlasStore.setState((s) => ({ mirror: { ...(s.mirror ?? EMPTY_SNAPSHOT), ...over } }));
  });
}

const flush = () => {
  const run = frames;
  frames = [];
  act(() => run.forEach((f) => f()));
};

const canvasEl = () => screen.getByRole("img") as HTMLCanvasElement;

beforeEach(() => {
  frames = [];
  clears = 0;
  fake.getMinimap.mockReset().mockImplementation(async () => mockRects(3, 0) satisfies RectsFrame);
  fake.getHighlightMarks.mockReset().mockImplementation(async () => {
    const generation = atlasStore.getState().mirror?.highlight?.generation ?? 0;
    return mockMarks(HIGHLIGHT_NODES.slice(0, 6).map((n) => n.id), HIGHLIGHT_NODES, 3, generation);
  });
  drawn.city = [];
  drawn.marks = [];
  fake.panTo.mockReset().mockResolvedValue(undefined);
  fake.setHeading.mockReset().mockResolvedValue(undefined);
  vi.stubGlobal("requestAnimationFrame", (cb: () => void) => frames.push(cb));
  const ctx = new Proxy({} as Record<string, unknown>, {
    get: (t, k) => (k === "clearRect" ? () => void clears++ : (t[k as string] ?? (() => {}))),
    set: (t, k, v) => ((t[k as string] = v), true),
  });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(ctx as unknown as CanvasRenderingContext2D);
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
    left: 0, top: 0, right: 216, bottom: 104, width: 216, height: 104, x: 0, y: 0, toJSON: () => ({}),
  });
  atlasStore.setState({
    mirror: { ...EMPTY_SNAPSHOT, repo: { name: "small", branch: null, rootLabel: "small", levels: [], git: "full" } },
  });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  atlasStore.setState({ mirror: null });
});

async function shown() {
  render(<Minimap />);
  await act(async () => {});
  setCamera([0, 0]);
}

test("it has an accessible name and fetches the city once the repository is open", async () => {
  await shown();
  expect(canvasEl().getAttribute("aria-label")).toMatch(/minimap/i);
  expect(canvasEl().tabIndex).toBe(0);
  expect(fake.getMinimap).toHaveBeenCalledTimes(1);
  expect(screen.queryByText(/no city to show/i)).toBeNull();
});

test("it fetches again on layoutChanged, not on camera moves", async () => {
  await shown();
  for (let i = 0; i < 5; i++) setCamera([i, 0]);
  await act(async () => {});
  expect(fake.getMinimap).toHaveBeenCalledTimes(1);
  setMirror({ layoutGeneration: 1 });
  await act(async () => {});
  expect(fake.getMinimap).toHaveBeenCalledTimes(2);
});

test("with no repository open it asks nothing and says there is no city", async () => {
  setMirror({ repo: null });
  render(<Minimap />);
  await act(async () => {});
  expect(fake.getMinimap).not.toHaveBeenCalled();
  expect(screen.getByText(/no city to show/i)).toBeTruthy();
  // No city, no key action: not a Tab stop (#587).
  expect(canvasEl().tabIndex).toBe(-1);
});

test("a failed fetch is quiet for noRepository", async () => {
  fake.getMinimap.mockRejectedValue({ error: { code: "noRepository", message: "x" } });
  const err = vi.spyOn(console, "error").mockImplementation(() => {});
  await shown();
  expect(err).not.toHaveBeenCalled();
  expect(screen.getByText(/no city to show/i)).toBeTruthy();
});

test("dragging the frame sends pan_to with the grabbed point under the pointer, once a frame", async () => {
  await shown();
  const [x, y] = px(10, 0); // inside the frame, 10 cells east of the centre
  fireEvent.pointerDown(canvasEl(), { clientX: x, clientY: y, button: 0, pointerId: 1 });
  flush();
  // The frame did not jump: the centre stays at the origin.
  expect(fake.panTo).toHaveBeenLastCalledWith([0, 0]);
  const [x2, y2] = px(10 + 125, 62.5);
  fireEvent.pointerMove(canvasEl(), { clientX: x2, clientY: y2, pointerId: 1 });
  fireEvent.pointerMove(canvasEl(), { clientX: x2, clientY: y2, pointerId: 1 });
  expect(fake.panTo).toHaveBeenCalledTimes(1);
  flush();
  expect(fake.panTo).toHaveBeenCalledTimes(2);
  const [[cx, cy]] = fake.panTo.mock.calls[1];
  expect(cx).toBeCloseTo(125, 6);
  expect(cy).toBeCloseTo(62.5, 6);
  // After the button is up, moves do nothing.
  fireEvent.pointerUp(canvasEl(), { pointerId: 1 });
  fireEvent.pointerMove(canvasEl(), { clientX: 10, clientY: 10, pointerId: 1 });
  flush();
  expect(fake.panTo).toHaveBeenCalledTimes(2);
});

test("pressing outside the frame recentres there", async () => {
  await shown();
  const [x, y] = px(-300, 150);
  fireEvent.pointerDown(canvasEl(), { clientX: x, clientY: y, button: 0, pointerId: 1 });
  flush();
  const [[cx, cy]] = fake.panTo.mock.calls[0];
  expect(cx).toBeCloseTo(-300, 6);
  expect(cy).toBeCloseTo(150, 6);
});

test("a press outside the city asks for the nearest point inside it", async () => {
  await shown();
  fireEvent.pointerDown(canvasEl(), { clientX: 5000, clientY: -5000, button: 0, pointerId: 1 });
  flush();
  expect(fake.panTo).toHaveBeenLastCalledWith([450, 300]);
});

test("arrow keys nudge the view from the keyboard, and other keys do nothing", async () => {
  await shown();
  fireEvent.keyDown(canvasEl(), { key: "ArrowUp" });
  flush();
  expect(fake.panTo).toHaveBeenLastCalledWith([0, 45]);
  fireEvent.keyDown(canvasEl(), { key: "ArrowLeft", shiftKey: true });
  flush();
  expect(fake.panTo).toHaveBeenLastCalledWith([-180, 0]);
  fireEvent.keyDown(canvasEl(), { key: "a" });
  flush();
  expect(fake.panTo).toHaveBeenCalledTimes(2);
});

test("with heading 0 there is no rotation control", async () => {
  await shown();
  expect(screen.queryByRole("button", { name: "Reset rotation" })).toBeNull();
  setCamera([0, 0], 100, 0.004);
  expect(screen.queryByRole("button", { name: "Reset rotation" })).toBeNull();
});

test("a rotated view shows Reset rotation, reachable by keyboard, and one activation sets heading 0", async () => {
  await shown();
  setCamera([0, 0], 100, Math.PI / 2);
  const button = screen.getByRole("button", { name: "Reset rotation" });
  button.focus();
  expect(document.activeElement).toBe(button);
  fireEvent.click(button);
  expect(fake.setHeading).toHaveBeenCalledWith(0);
  expect(document.activeElement).toBe(canvasEl());
  setCamera([0, 0], 100, 0);
  expect(screen.queryByRole("button", { name: "Reset rotation" })).toBeNull();
});

test("nothing is redrawn while the camera is still", async () => {
  await shown();
  const before = clears;
  setMirror({ lens: "size" });
  setMirror({ index: { ...EMPTY_SNAPSHOT.index, done: 5 } });
  expect(clears).toBe(before);
  setCamera([40, 0]);
  expect(clears).toBeGreaterThan(before);
});

const lit = (generation: number) => ({ label: "Search: x", lit: 6, districts: 3, notOnMap: 0, generation });

test("nothing lit: no marks are asked for and the city is not dimmed", async () => {
  await shown();
  expect(fake.getHighlightMarks).not.toHaveBeenCalled();
  expect(drawn.marks).toEqual([]);
  expect(drawn.city.at(-1)).toBe(false);
});

test("the marks are fetched when the highlight's generation moves, drawn over a dimmed city, and dropped on clear", async () => {
  await shown();
  setMirror({ highlight: lit(1) });
  await act(async () => {});
  expect(fake.getHighlightMarks).toHaveBeenCalledTimes(1);
  expect(drawn.marks.at(-1)).toBe(1);
  expect(drawn.city.at(-1)).toBe(true);
  // Camera moves and other fields fetch nothing.
  setCamera([30, 0]);
  setMirror({ lens: "size" });
  await act(async () => {});
  expect(fake.getHighlightMarks).toHaveBeenCalledTimes(1);
  // A new generation: fetched and drawn again.
  setMirror({ highlight: lit(2) });
  await act(async () => {});
  expect(fake.getHighlightMarks).toHaveBeenCalledTimes(2);
  expect(drawn.marks.at(-1)).toBe(2);
  // Cleared: the marks go and the city is plain again.
  const marksDrawn = drawn.marks.length;
  setMirror({ highlight: null });
  await act(async () => {});
  expect(fake.getHighlightMarks).toHaveBeenCalledTimes(2);
  expect(drawn.marks.length).toBe(marksDrawn);
  expect(drawn.city.at(-1)).toBe(false);
});

test("notFound for the marks (cleared meanwhile) is quiet and draws none", async () => {
  fake.getHighlightMarks.mockRejectedValue({ error: { code: "notFound", message: "nothing is lit" } });
  const err = vi.spyOn(console, "error").mockImplementation(() => {});
  await shown();
  setMirror({ highlight: lit(1) });
  await act(async () => {});
  expect(fake.getHighlightMarks).toHaveBeenCalledTimes(1);
  expect(err).not.toHaveBeenCalled();
  expect(drawn.marks).toEqual([]);
});
