// The Path between tool (#510) against the mock backend's small repository:
// lib.rs and main.rs depend on each other, and main.rs reaches
// "<b>not bold</b>.rs" only through a Possible edge, which paths leave out
// (ui/src/api/mock/links.ts). The mock cannot answer "the other way round";
// that test spies the query.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { App } from "../App";
import { api } from "../api/client";
import { ApiFailure } from "../api/backend";
import { scenarios } from "../api/mock/fixture";
import { atlasStore, connect, setLocal } from "../state/store";
import { DEFAULT_CONFIG } from "../shell";
import { noteLit } from "../state/litSet";

const [main, lib, bold] = scenarios.small.nodes;

async function select(id: string | null) {
  await act(() => (id ? api.select(id) : api.clearSelection()));
  await waitFor(() => expect(atlasStore.getState().mirror?.selection?.id ?? null).toBe(id));
}

function openPath() {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  const panel = screen.getByLabelText("Tool panel");
  fireEvent.click(within(panel).getByRole("radio", { name: "Path between" }));
  return panel;
}

async function pick(panel: HTMLElement, slot: "From" | "To", id: string) {
  await select(id);
  await waitFor(() => expect(within(panel).getByRole("button", { name: `Use selection for ${slot}` })).toHaveProperty("disabled", false));
  fireEvent.click(within(panel).getByRole("button", { name: `Use selection for ${slot}` }));
}

const summary = () => screen.getByTestId("path-summary").textContent;

beforeEach(async () => {
  setLocal({ shell: { ...DEFAULT_CONFIG }, openTool: null });
  await connect(api, atlasStore);
  await waitFor(() => expect(atlasStore.getState().mirror?.repo).toBeTruthy());
  await select(null);
  // The small scenario's connections are not "ready" in its snapshot; the mock answers anyway.
  const m = atlasStore.getState().mirror!;
  atlasStore.setState({ mirror: { ...m, links: { ...m.links, phase: "ready" } } } as never);
});
afterEach(async () => {
  cleanup();
  vi.restoreAllMocks();
  setLocal({ openTool: null });
  await act(() => api.clearHighlight());
});

test("the tool picker lists Path between; the slots start empty and take the selection", async () => {
  const panel = openPath();
  expect(within(panel).getByTestId("path-slot-from").textContent).toBe("Nothing picked");
  expect(within(panel).getByText("Pick two nodes to see how they connect.")).toBeTruthy();
  expect(within(panel).getByRole("button", { name: "Use selection for From" })).toHaveProperty("disabled", true);
  await pick(panel, "From", lib.id);
  expect(within(panel).getByTestId("path-slot-from").textContent).toBe(lib.path);
  expect(within(panel).getByText("Pick two nodes to see how they connect.")).toBeTruthy();
});

test("a path: the chain of files, lit on the map, flown to its start", async () => {
  const light = vi.spyOn(api, "setHighlight");
  const fly = vi.spyOn(api, "flyTo");
  const ask = vi.spyOn(api, "getPathsBetween");
  const panel = openPath();
  await pick(panel, "From", lib.id);
  await pick(panel, "To", main.id);
  await waitFor(() => expect(screen.getByTestId("path-summary")).toBeTruthy());
  expect(ask).toHaveBeenLastCalledWith(lib.id, main.id, 20, false);
  expect(summary()).toBe("lib.rs depends on main.rs, through each path below. 1 shortest path.");
  const steps = within(panel).getByRole("list", { name: "Files on path 1" });
  expect(within(steps).getAllByRole("listitem").length).toBe(2);
  await waitFor(() => expect(light).toHaveBeenLastCalledWith("Path: lib.rs to main.rs, path 1", [lib.id, main.id], [0, 0]));
  expect(fly).toHaveBeenCalledWith({ node: lib.id });
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Path: lib.rs to main.rs, path 1"));
  expect(ask).toHaveBeenLastCalledWith(lib.id, main.id, 20, false);
  // The mock says how sure it is of each edge: the path's weakest link and each step's.
  expect(screen.getByTestId("path-weakest").textContent).toMatch(/^Weakest link: /);
  expect(screen.getAllByTestId("path-step-confidence").length).toBe(1);
});

test("Include Possible connections asks again, and a path through a Possible edge appears", async () => {
  const ask = vi.spyOn(api, "getPathsBetween");
  const panel = openPath();
  await pick(panel, "From", main.id);
  await pick(panel, "To", bold.id);
  await waitFor(() => expect(summary()).toMatch(/^No path from main\.rs/));
  fireEvent.click(within(panel).getByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(ask).toHaveBeenLastCalledWith(main.id, bold.id, 20, true));
  await waitFor(() => expect(summary()).toMatch(/depends on/));
  expect(screen.getByTestId("path-weakest").textContent).toBe("Weakest link: possible");
  expect(within(panel).getAllByRole("button", { name: /Possible connection from the step before/ }).length).toBe(1);
});

test("the other way round: the answer says which direction it found", async () => {
  const real = api.getPathsBetween.bind(api);
  vi.spyOn(api, "getPathsBetween").mockImplementation(async (f, t, m) => {
    const one = await real(f, t, m);
    const s = one.meta.summary;
    return { ...one, meta: { ...one.meta, summary: s.query === "paths" ? { ...s, direction: "toFrom" as const } : s } };
  });
  const panel = openPath();
  await pick(panel, "From", main.id);
  await pick(panel, "To", lib.id);
  await waitFor(() => expect(summary()).toMatch(/^Nothing links main\.rs to lib\.rs\. The other way round, lib\.rs depends on main\.rs/));
  // The legend names the path the way it runs (#580).
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Path: lib.rs to main.rs, path 1"));
});

test("no path says both directions were tried, and offers nothing that would ask the same again", async () => {
  const clear = vi.spyOn(api, "clearHighlight");
  const panel = openPath();
  await pick(panel, "From", main.id);
  await pick(panel, "To", bold.id);
  await waitFor(() => expect(summary()).toBe(`No path from main.rs to ${bold.name} , and none from ${bold.name} to main.rs. Both directions were tried.`.replace(" ,", ",")));
  expect(clear).not.toHaveBeenCalled();
  expect(within(panel).queryByRole("button", { name: /^Ask from/ })).toBeNull();
  // Repository text is text, never markup.
  expect(panel.querySelector("b")).toBeNull();
});

test("swap and clear; the same node on both ends is not asked", async () => {
  const ask = vi.spyOn(api, "getPathsBetween");
  const panel = openPath();
  await pick(panel, "From", lib.id);
  await pick(panel, "To", lib.id);
  expect(within(panel).getByText("Both ends are the same node.")).toBeTruthy();
  expect(ask).not.toHaveBeenCalled();
  await pick(panel, "To", main.id);
  await waitFor(() => expect(summary()).toMatch(/^lib\.rs depends on main\.rs/));
  fireEvent.click(within(panel).getByRole("button", { name: "Swap" }));
  expect(within(panel).getByTestId("path-slot-from").textContent).toBe(main.path);
  await waitFor(() => expect(summary()).toMatch(/^main\.rs depends on lib\.rs/));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight).toBeTruthy());
  fireEvent.click(within(panel).getByRole("button", { name: "Clear To" }));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight ?? null).toBeNull());
  expect(within(panel).getByText("Pick two nodes to see how they connect.")).toBeTruthy();
});

test("several paths: choosing one lights it; closing the panel clears the map", async () => {
  const real = api.getPathsBetween.bind(api);
  vi.spyOn(api, "getPathsBetween").mockImplementation(async (f, t, m) => {
    const one = await real(f, t, m);
    const [a, b] = one.rows;
    // A second, longer-named path through the third file.
    const row = (r: typeof a, group: number, count: number) => ({ ...r!, group, count });
    return { ...one, rows: [row(a, 0, 0), row(b, 0, 1), row(a, 1, 0), row(bold ? { ...b!, id: bold.id, name: "alt.rs", path: "src/alt.rs" } : b, 1, 1), row(b, 1, 2)] };
  });
  const light = vi.spyOn(api, "setHighlight");
  const panel = openPath();
  await pick(panel, "From", lib.id);
  await pick(panel, "To", main.id);
  await waitFor(() => expect(summary()).toMatch(/2 shortest paths\.$/));
  const group = within(panel).getByRole("radiogroup", { name: "Paths" });
  expect(within(group).getAllByRole("radio").map((r) => r.getAttribute("aria-label"))).toEqual(["Path 1, 2 files", "Path 2, 3 files"]);
  fireEvent.click(within(group).getByRole("radio", { name: "Path 2, 3 files" }));
  await waitFor(() => expect(light).toHaveBeenLastCalledWith("Path: lib.rs to main.rs, path 2", [lib.id, bold.id, main.id], [0, 0, 0]));
  expect(within(panel).getByRole("list", { name: "Files on path 2" })).toBeTruthy();
  const save = vi.spyOn(api, "exportList");
  await act(async () => { fireEvent.click(within(panel).getByRole("button", { name: "Export JSON" })); });
  expect(save.mock.calls[0][0]).toEqual({
    name: "path", columns: ["step", "kind", "name", "path", "line", "incomingConfidence"],
    rows: [
      [1, "file", lib.name, lib.path, "", ""],
      [2, "file", "alt.rs", "src/alt.rs", "", "likely"],
      [3, "file", main.name, main.path, "", "likely"],
    ],
  });
  cleanup();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight ?? null).toBeNull());
});

test("a truncated path response warns before export", async () => {
  const frame = await api.getPathsBetween(lib.id, main.id, 1);
  vi.spyOn(api, "getPathsBetween").mockResolvedValue({ ...frame, rows: frame.rows.slice(0, 1) });
  const panel = openPath();
  await pick(panel, "From", lib.id);
  await pick(panel, "To", main.id);
  expect((await within(panel).findByTestId("export-partial")).textContent).toContain("Only results returned");
});

test("an exported same-file path distinguishes its two symbols", async () => {
  const save = vi.spyOn(api, "exportList");
  const frame = await api.getPathsBetween(lib.id, main.id, 1);
  const from = { ...lib, name: "run", path: "src/main.rs", kind: "symbol" as const };
  const to = { ...main, name: "read", path: from.path, kind: "symbol" as const };
  vi.spyOn(api, "getPathsBetween").mockResolvedValue({
    meta: { ...frame.meta, grain: "symbol", summary: { query: "paths", from, to, direction: "fromTo", paths: 1 } },
    rows: [
      { ...frame.rows[0], ...from, line: 10, confidence: "exact" },
      { ...frame.rows[1], ...to, line: 22, confidence: "exact" },
    ],
  });
  const panel = openPath();
  await pick(panel, "From", from.id);
  await pick(panel, "To", to.id);
  const csv = await within(panel).findByRole("button", { name: "Export CSV" });
  await act(async () => { fireEvent.click(csv); });
  expect(save.mock.calls[0][0].rows).toEqual([
    [1, "symbol", "run", from.path, 10, ""],
    [2, "symbol", "read", from.path, 22, "exact"],
  ]);
});

test("a failed query is said, not hidden", async () => {
  vi.spyOn(api, "getPathsBetween").mockRejectedValue(new Error("boom"));
  const panel = openPath();
  await pick(panel, "From", lib.id);
  await pick(panel, "To", main.id);
  await waitFor(() => expect(within(panel).getByRole("alert").textContent).toBe("The paths could not be found."));
  vi.restoreAllMocks();
  void ApiFailure;
});

test("before the connections are found nothing is asked and nothing is called missing", async () => {
  const ask = vi.spyOn(api, "getPathsBetween");
  const m = atlasStore.getState().mirror!;
  atlasStore.setState({ mirror: { ...m, links: { ...m.links, phase: "resolving" } } } as never);
  const panel = openPath();
  await pick(panel, "From", lib.id);
  await pick(panel, "To", main.id);
  expect(within(panel).getByTestId("path-links").textContent).toMatch(/not found yet/);
  expect(ask).not.toHaveBeenCalled();
  expect(screen.queryByTestId("path-summary")).toBeNull();
});

test("links-many: several paths, switching them moves the lit set and the legend, and the cap is 20 (#580)", async () => {
  const { createMockLinks } = await import("../api/mock/links");
  const { LINKS_NODES } = await import("../api/mock/fixture");
  const links = createMockLinks(() => LINKS_NODES, () => true, () => true);
  const targets = LINKS_NODES.filter((n) => n.kind === "file");
  expect(targets.length).toBeGreaterThan(23);
  const target = targets[23]!;
  // The panel is on the small scenario: ask the many-files mock for the same start and a far file.
  vi.spyOn(api, "getPathsBetween").mockImplementation((f, _t, m, p) => links.getPathsBetween(f, target.id, m, p));
  const light = vi.spyOn(api, "setHighlight");
  const panel = openPath();
  await pick(panel, "From", main.id);
  await pick(panel, "To", lib.id);
  await waitFor(() => expect(summary()).toMatch(/20 shortest paths\.$/));
  const radios = within(panel).getAllByRole("radio", { name: /^Path \d+, 3 files$/ });
  expect(radios).toHaveLength(20);
  expect(within(panel).getByText("Showing the first 20; there may be more of the same length.")).toBeTruthy();
  const first = within(panel).getByRole("list", { name: "Files on path 1" }).textContent;
  await waitFor(() => expect(light).toHaveBeenLastCalledWith(`Path: main.rs to ${target.name}, path 1`, expect.any(Array), [0, 0, 0]));
  fireEvent.click(radios[1]!);
  await waitFor(() => expect(light).toHaveBeenLastCalledWith(`Path: main.rs to ${target.name}, path 2`, expect.any(Array), [0, 0, 0]));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe(`Path: main.rs to ${target.name}, path 2`));
  const second = within(panel).getByRole("list", { name: "Files on path 2" }).textContent;
  expect(second).not.toBe(first);
  const ids = (light.mock.lastCall![1] as string[]);
  expect(ids[0]).toBe(main.id);
  expect(ids[2]).toBe(target.id);
});

const closers: [string, (panel: HTMLElement) => void][] = [
  ["the Tools rail button", () => fireEvent.click(screen.getByRole("button", { name: "Tools" }))],
  ["Esc", (panel) => {
    const radio = within(panel).getByRole("radio", { name: "Path between" });
    radio.focus();
    fireEvent.keyDown(radio, { key: "Escape" });
  }],
  ["switching tool", (panel) => fireEvent.click(within(panel).getByRole("radio", { name: "Blast radius" }))],
  ["the Lenses button", () => fireEvent.click(screen.getByRole("button", { name: "Lenses" }))],
];

for (const [name, close] of closers) {
  test(`path lit, then search keeps a set: ${name} leaves the kept set (#580)`, async () => {
    const clear = vi.spyOn(api, "clearHighlight");
    const panel = openPath();
    await pick(panel, "From", lib.id);
    await pick(panel, "To", main.id);
    await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Path: lib.rs to main.rs, path 1"));
    // The selection moved to the node the search kept; no tool should clear what is not its own.
    noteLit("Search: kept");
    await act(() => api.setHighlight("Search: kept", [lib.id], [0]));
    await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: kept"));
    // Blast radius lights its own set for a selection, which is right; nothing is selected here.
    await select(null);
    close(panel);
    await act(async () => {});
    expect(clear).not.toHaveBeenCalled();
    expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: kept");
  });
}
