import { afterEach, beforeEach, expect, test } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { App } from "../App";
import { atlasStore, setLayout, setLocal } from "../state/store";
import { EMPTY_SNAPSHOT } from "../state/reduce";
import { DEFAULT_CONFIG } from "../shell";

function reset(over: Partial<typeof DEFAULT_CONFIG> = {}) {
  setLocal({ shell: { ...DEFAULT_CONFIG, ...over } });
  setLayout({ inspectorWidth: 420, inspectorCollapsed: false });
}

beforeEach(() => reset());
afterEach(() => reset());

const regions = () =>
  [...document.querySelectorAll("[data-region]")].map((e) => e.getAttribute("data-region"));

test("the overlay arrangement has the five M1 regions, Search once a repository is open (#466), and no Ask", () => {
  render(<App />);
  expect(regions()).toEqual(["identity", "rail", "map-corner", "inspector", "status"]);
  for (const name of ["Identity bar", "Tool rail", "Minimap and legend", "Inspector", "Status"]) {
    expect(screen.getByLabelText(name)).toBeTruthy();
  }
  expect(screen.queryByRole("search")).toBeNull();
  expect(screen.queryByLabelText(/ask/i)).toBeNull();
  act(() => {
    atlasStore.setState({ mirror: { ...EMPTY_SNAPSHOT, repo: { name: "r", branch: null, rootLabel: "~/r", levels: [], git: "none" } } });
  });
  expect(regions()).toEqual(["identity", "search", "rail", "map-corner", "inspector", "status"]);
  expect(screen.getByRole("search", { name: "Search" })).toBeTruthy();
  // Every region is a panel, so a key pressed inside one is not forwarded.
  for (const el of document.querySelectorAll("[data-region]")) {
    expect(el.hasAttribute("data-panel")).toBe(true);
  }
  // The sample panels are for the shell's measuring runs only.
  expect(screen.queryByLabelText("Translucent panel")).toBeNull();
  expect(screen.queryByLabelText("Opaque panel")).toBeNull();
  act(() => {
    atlasStore.setState({ mirror: null });
  });
});

test("the input surface is first and no region contains it", () => {
  render(<App />);
  const surface = document.querySelector(".input-surface");
  expect(surface).toBeTruthy();
  const container = document.querySelector(".regions");
  expect(container?.contains(surface)).toBe(false);
  // Painted order: the surface, then the regions above it.
  expect(surface?.compareDocumentPosition(container as Node)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
});

test("the sample panels replace the regions when the shell asks for them", () => {
  reset({ samplePanels: true });
  render(<App />);
  expect(screen.getByLabelText("Translucent panel")).toBeTruthy();
  expect(screen.getByLabelText("Opaque panel")).toBeTruthy();
  expect(regions()).toEqual([]);
});

test("the inspector opens at 420 px, collapses and expands", () => {
  render(<App />);
  const inspector = () => screen.getByLabelText("Inspector") as HTMLElement;
  expect(inspector().style.width).toBe("420px");
  fireEvent.click(screen.getByRole("button", { name: "Collapse inspector" }));
  expect(atlasStore.getState().local.layout.inspectorCollapsed).toBe(true);
  expect(inspector().classList.contains("is-collapsed")).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Expand inspector" }));
  expect(inspector().style.width).toBe("420px");
});

test("the handle resizes with the arrow keys and collapses with Enter", () => {
  render(<App />);
  const handle = screen.getByRole("separator", { name: "Resize inspector" });
  expect(handle.getAttribute("tabindex")).toBe("0");
  expect(handle.getAttribute("aria-valuenow")).toBe("420");
  fireEvent.keyDown(handle, { key: "ArrowLeft" });
  expect(atlasStore.getState().local.layout.inspectorWidth).toBe(436);
  fireEvent.keyDown(handle, { key: "ArrowRight", shiftKey: true });
  expect(atlasStore.getState().local.layout.inspectorWidth).toBe(372);
  fireEvent.keyDown(handle, { key: "Home" });
  expect(screen.getByLabelText("Inspector").style.width).toBe("320px");
  fireEvent.keyDown(handle, { key: "Enter" });
  expect(atlasStore.getState().local.layout.inspectorCollapsed).toBe(true);
});

test("a drag on the handle sets the width and stops on release", () => {
  render(<App />);
  const handle = screen.getByRole("separator", { name: "Resize inspector" });
  const width = window.innerWidth;
  fireEvent.pointerDown(handle, { button: 0, pointerId: 1 });
  fireEvent.pointerMove(handle, { clientX: width - 500, pointerId: 1 });
  expect(atlasStore.getState().local.layout.inspectorWidth).toBe(Math.min(500, Math.floor(width / 2)));
  fireEvent.pointerUp(handle, { pointerId: 1 });
  fireEvent.pointerMove(handle, { clientX: width - 330, pointerId: 1 });
  expect(atlasStore.getState().local.layout.inspectorWidth).not.toBe(330);
});

test("the width shown follows the store", () => {
  render(<App />);
  act(() => setLayout({ inspectorWidth: 9999 }));
  // Clamped to half the window.
  const shown = Number.parseInt(screen.getByLabelText("Inspector").style.width, 10);
  expect(shown).toBe(Math.floor(window.innerWidth / 2));
});
