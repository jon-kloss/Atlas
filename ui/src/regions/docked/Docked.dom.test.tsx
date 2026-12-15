// The docked arrangement (#128): each of the three webviews shows its own
// regions, built from the overlay's components, and the widths go through
// Rust's snapshot (here the mock backend, which clamps as Rust does).
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { createApi, type Api } from "../../api/client";
import { createMockBackend } from "../../api/mock/index";
import { App } from "../../App";
import { DEFAULT_CONFIG, type Region, type ShellConfig } from "../../shell";
import { applyEvent } from "../../state/reduce";
import { atlasStore, createAtlasStore, setLocal } from "../../state/store";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../../api/client", async (original) => ({
  ...(await original<typeof import("../../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

async function show(region: Region, over: Partial<ShellConfig> = {}) {
  held.api = createApi(createMockBackend("small"));
  const snapshot = await held.api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  setLocal({ shell: { ...DEFAULT_CONFIG, layout: "docked", region, ...over } });
  const view = render(<App />);
  await act(async () => {
    await new Promise((r) => setTimeout(r, 10));
  });
  return view;
}

const docked = () => atlasStore.getState().mirror?.docked;
const regions = () =>
  [...document.querySelectorAll("[data-region]")].map((e) => e.getAttribute("data-region"));

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
});
afterEach(() => {
  atlasStore.setState(createAtlasStore().getState());
});

test("each docked webview shows its own regions and together they show every M1 region once", async () => {
  const seen: (string | null)[] = [];
  for (const region of ["top", "rail", "inspector"] as const) {
    const view = await show(region);
    seen.push(...regions());
    // Nothing forwards input here: the map takes it natively.
    expect(document.querySelector(".input-surface")).toBeNull();
    view.unmount();
  }
  expect(seen.sort()).toEqual(["identity", "inspector", "map-corner", "rail", "status"]);
});

test("the top bar holds the identity bar and the hover readout", async () => {
  await show("top");
  expect(regions()).toEqual(["identity"]);
  expect(screen.getByLabelText("Identity bar")).toBeTruthy();
  expect(screen.getByTestId("hover-line")).toBeTruthy();
  // Expanded inspector: no expand button.
  expect(screen.queryByRole("button", { name: "Expand inspector" })).toBeNull();
});

test("the rail column widens while a tool panel is open", async () => {
  await show("rail");
  expect(regions()).toEqual(["rail"]);
  fireEvent.click(screen.getByRole("button", { name: "Lenses" }));
  await waitFor(() => expect(docked()?.left).toBe(352));
  expect(screen.getByLabelText("Tool panel")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Lenses" }));
  await waitFor(() => expect(docked()?.left).toBe(72));
});

test("the inspector column stacks inspector, minimap and legend, and status", async () => {
  await show("inspector");
  expect(regions()).toEqual(["inspector", "map-corner", "status"]);
  expect(screen.getByLabelText("Minimap and legend")).toBeTruthy();
  // The frame fills the column: Rust sets its width.
  expect(screen.getByLabelText("Inspector").style.width).toBe("");
});

test("the inspector's handle and collapse go through the shared sizes", async () => {
  await show("inspector");
  const handle = screen.getByRole("separator", { name: "Resize inspector" });
  fireEvent.keyDown(handle, { key: "ArrowLeft" });
  await waitFor(() => expect(docked()?.right).toBe(436));
  fireEvent.keyDown(handle, { key: "Home" });
  await waitFor(() => expect(docked()?.right).toBe(320));
  fireEvent.click(screen.getByRole("button", { name: "Collapse inspector" }));
  await waitFor(() => expect(docked()?.right).toBe(0));
  expect(screen.getByLabelText("Inspector").classList.contains("is-collapsed")).toBe(true);
});

test("a drag measures from where it started", async () => {
  await show("inspector");
  const handle = screen.getByRole("separator", { name: "Resize inspector" });
  fireEvent.pointerDown(handle, { button: 0, pointerId: 1, screenX: 1000 });
  fireEvent.pointerMove(handle, { pointerId: 1, screenX: 900 });
  fireEvent.pointerUp(handle, { pointerId: 1, screenX: 900 });
  await waitFor(() => expect(docked()?.right).toBe(520));
});

test("the top bar brings a collapsed inspector back at its last width", async () => {
  await show("top");
  await act(async () => {
    await held.api.setDockedSizes({ right: 500 });
    await held.api.setDockedSizes({ right: 0 });
  });
  const expand = await screen.findByRole("button", { name: "Expand inspector" });
  fireEvent.click(expand);
  await waitFor(() => expect(docked()?.right).toBe(500));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Expand inspector" })).toBeNull());
});

test("the expand control takes the focus when the inspector collapses (#587)", async () => {
  await show("top");
  await act(async () => {
    await held.api.setDockedSizes({ right: 500 });
    await held.api.setDockedSizes({ right: 0 });
  });
  const expand = await screen.findByRole("button", { name: "Expand inspector" });
  expect(document.activeElement).toBe(expand);
});

test("the notice shows when docked layout was not forced, and is dismissed", async () => {
  await show("inspector", { notice: true, reason: "self-test-failed", detail: "opaque" });
  expect(screen.getByText("Transparent layer not available.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByText("Transparent layer not available.")).toBeNull();
});

test("no notice for a forced docked layout", async () => {
  await show("inspector", { notice: false, reason: "forced" });
  expect(screen.queryByText("Transparent layer not available.")).toBeNull();
});

test("a close request opens a collapsed inspector so its prompt can be seen", async () => {
  await show("inspector");
  await act(async () => {
    await held.api.setDockedSizes({ right: 480 });
    await held.api.setDockedSizes({ right: 0 });
  });
  await waitFor(() => expect(docked()?.right).toBe(0));
  // Rust's `closeRequested` (the window was asked to close with unsaved edits).
  act(() => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: { ...mirror, closeRequest: mirror.closeRequest + 1 } });
  });
  await waitFor(() => expect(docked()?.right).toBe(480));
});

test("key steps start from the column as drawn when Rust drew it narrower", async () => {
  await show("inspector");
  await act(async () => {
    await held.api.setDockedSizes({ right: 1600 });
  });
  // The page is this webview: as wide as the column Rust drew.
  const drawn = window.innerWidth;
  expect(drawn).toBeLessThan(1600);
  const handle = screen.getByRole("separator", { name: "Resize inspector" });
  await waitFor(() => expect(handle.getAttribute("aria-valuenow")).toBe(String(drawn)));
  fireEvent.keyDown(handle, { key: "ArrowRight" });
  await waitFor(() => expect(docked()?.right).toBe(Math.max(320, drawn - 16)));
});

test("docked rail: the Cycles panel shows the lit count itself, and Esc closes the panel (#549)", async () => {
  await show("rail");
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  fireEvent.click(screen.getByRole("radio", { name: "Cycles" }));
  fireEvent.click(await screen.findByRole("button", { name: /^Ring of 2 files/ }));
  await waitFor(() => expect(screen.getByTestId("cycle-lit").textContent).toBe("2 members are lit on the map."));
  // The legend is another webview here: nothing else in this one confirms the light.
  expect(screen.queryByRole("group", { name: "Legend" })).toBeNull();
  const radio = screen.getByRole("radio", { name: "Files" });
  radio.focus();
  fireEvent.keyDown(radio, { key: "Escape" });
  await waitFor(() => expect(screen.queryByLabelText("Tool panel")).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tools" }));
  await act(() => held.api.clearHighlight());
});
