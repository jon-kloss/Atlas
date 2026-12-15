// The hover readout (#131): text from `hoverChanged`, following the pointer
// over the map, hidden over panels and while a button is held, and never
// taking pointer events.
import { afterEach, expect, test, vi } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { api } from "../api/client";
import type { NodeRef, Snapshot } from "../api/bindings";
import fixture from "../state/fixture.json";
import { createAtlasStore, type AtlasStore } from "../state/store";
import { HoverCard, HoverLine, cardPosition, kindLabel } from "./HoverCard";
import { stopSideNavigation } from "../input/InputSurface";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const node: NodeRef = {
  id: "42",
  kind: "file",
  name: "lib.rs",
  path: "crates/core/src/lib.rs",
};

function storeWith(hover: NodeRef | null): AtlasStore {
  const store = createAtlasStore();
  const snapshot = (fixture as unknown as { snapshot: Snapshot }).snapshot;
  store.setState({ mirror: { ...snapshot, hover } });
  return store;
}

function setHover(store: AtlasStore, hover: NodeRef | null) {
  act(() => {
    const m = store.getState().mirror;
    if (m) store.setState({ mirror: { ...m, hover } });
  });
}

function surface(): HTMLElement {
  const el = document.createElement("div");
  el.className = "input-surface";
  document.body.append(el);
  return el;
}

function move(target: Element, x: number, y: number, buttons = 0) {
  act(() => {
    target.dispatchEvent(
      new MouseEvent("pointermove", { bubbles: true, clientX: x, clientY: y, buttons }),
    );
  });
}

test("the card shows name, kind and path as text beside the pointer", () => {
  const store = storeWith(node);
  const map = surface();
  render(<HoverCard store={store} />);
  const card = screen.getByTestId("hover-card");
  // Not over the map yet: hidden.
  expect(card.hidden).toBe(true);
  move(map, 100, 120);
  expect(card.hidden).toBe(false);
  expect(card.textContent).toBe("lib.rsFilecrates/core/src/lib.rs");
  expect(card.style.left).toBe("116px");
  expect(card.style.top).toBe("140px");
  move(map, 300, 200);
  expect(card.style.left).toBe("316px");
  map.remove();
});

test("repository text is inserted as text, never as markup", () => {
  const store = storeWith({ ...node, name: "<img src=x onerror=alert(1)>" });
  const map = surface();
  render(<HoverCard store={store} />);
  move(map, 10, 10);
  const card = screen.getByTestId("hover-card");
  expect(card.querySelector("img")).toBeNull();
  expect(card.textContent).toContain("<img src=x onerror=alert(1)>");
  map.remove();
});

test("hidden over a panel, while a button is held, and with nothing hovered", () => {
  const store = storeWith(node);
  const map = surface();
  const panel = document.createElement("section");
  panel.setAttribute("data-panel", "");
  document.body.append(panel);
  render(<HoverCard store={store} />);
  const card = screen.getByTestId("hover-card");
  move(map, 50, 50);
  expect(card.hidden).toBe(false);
  move(panel, 60, 50);
  expect(card.hidden).toBe(true);
  move(map, 50, 50);
  expect(card.hidden).toBe(false);
  move(map, 70, 50, 1);
  expect(card.hidden).toBe(true);
  act(() => {
    map.dispatchEvent(new MouseEvent("pointerup", { bubbles: true, clientX: 70, clientY: 50 }));
  });
  expect(card.hidden).toBe(false);
  setHover(store, null);
  expect(card.hidden).toBe(true);
  map.remove();
  panel.remove();
});

test("the card never takes pointer events", () => {
  const store = storeWith(node);
  render(<HoverCard store={store} />);
  // Set on the element itself, not only in the stylesheet.
  expect(screen.getByTestId("hover-card").style.pointerEvents).toBe("none");
});

test("near the window's edges the card flips to stay inside", () => {
  expect(cardPosition(100, 100, 1280, 800)).toEqual({
    left: 116,
    top: 120,
    flipX: false,
    flipY: false,
  });
  const p = cardPosition(1200, 780, 1280, 800);
  expect(p.flipX && p.flipY).toBe(true);
  expect(p.left).toBe(1184);
  expect(p.top).toBe(760);
});

test("the docked line shows the same text", () => {
  const store = storeWith(null);
  render(<HoverLine store={store} />);
  const line = screen.getByTestId("hover-line");
  expect(line.textContent).toBe("Point at the map");
  setHover(store, { ...node, kind: "unit", name: "core", path: null });
  expect(line.textContent).toBe("core" + kindLabel("unit"));
});

test("side buttons do not navigate the webview; other buttons are left alone", () => {
  for (const [button, stopped] of [
    [3, true],
    [4, true],
    [0, false],
    [1, false],
  ] as const) {
    const e = new MouseEvent("mouseup", { button, cancelable: true });
    stopSideNavigation(e);
    expect(e.defaultPrevented).toBe(stopped);
  }
});

test("under a class lens the readout names the file's class, never colour alone (#444)", async () => {
  const ask = vi.spyOn(api, "getOverview").mockResolvedValue({
    kind: "file",
    lensValues: [{ lens: "unused", value: 40, class: "Possibly unused" }],
  } as unknown as Awaited<ReturnType<typeof api.getOverview>>);
  const store = storeWith(node);
  act(() => {
    const m = store.getState().mirror!;
    store.setState({ mirror: { ...m, lens: "unused" } });
  });
  render(<HoverLine store={store} />);
  await waitFor(() => expect(screen.getByTestId("hover-class").textContent).toBe("Unused: Possibly unused"));
  expect(ask).toHaveBeenCalledWith("42");
  // Another lens: no class line, and nothing asked again.
  act(() => {
    const m = store.getState().mirror!;
    store.setState({ mirror: { ...m, lens: "size" } });
  });
  expect(screen.queryByTestId("hover-class")).toBeNull();
  expect(ask).toHaveBeenCalledTimes(1);
});
