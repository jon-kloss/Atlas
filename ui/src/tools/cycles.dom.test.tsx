// The Cycles and Unused tools (#509) against the mock backend's small
// repository (main.rs and lib.rs call each other: one ring of two files) and
// frames made up for the states the mock does not reach.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { App } from "../App";
import { api } from "../api/client";
import { ApiFailure } from "../api/backend";
import type { LinkRow, LinksFrame } from "../api/frame";
import { scenarios } from "../api/mock/fixture";
import { atlasStore, connect, setLocal } from "../state/store";
import { noteLit } from "../state/litSet";
import { DEFAULT_CONFIG } from "../shell";

const [main, lib, bold] = scenarios.small.nodes;

function openTool(name: string) {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  const panel = screen.getByLabelText("Tool panel");
  fireEvent.click(within(panel).getByRole("radio", { name }));
  return panel;
}

const row = (i: number, over: Partial<LinkRow> = {}): LinkRow => ({
  id: i.toString(16).padStart(16, "0"),
  kind: "file",
  direction: null,
  edgeKind: null,
  confidence: null,
  depth: 0,
  level: null,
  count: 0,
  group: 0,
  line: 0,
  name: `f${i}.rs`,
  path: `src/f${i}.rs`,
  ...over,
});

const cyclesFrame = (rows: LinkRow[], sizes: number[], modules = false): LinksFrame => ({
  meta: { total: rows.length, grain: "file", includePossible: false, summary: { query: "cycles", modules, sizes } },
  rows,
});

beforeEach(async () => {
  setLocal({ shell: { ...DEFAULT_CONFIG }, openTool: null });
  await connect(api, atlasStore);
  await waitFor(() => expect(atlasStore.getState().mirror?.repo).toBeTruthy());
});
afterEach(async () => {
  cleanup();
  vi.restoreAllMocks();
  setLocal({ openTool: null });
  await act(() => api.clearHighlight());
});

test("the picker lists Path between, Cycles and Unused after Blast radius", () => {
  const panel = openTool("Cycles");
  const pick = within(panel).getByRole("radiogroup", { name: "Tool" });
  expect(within(pick).getAllByRole("radio").map((r) => (r as HTMLInputElement).nextElementSibling?.textContent)).toEqual([
    "Blast radius",
    "Path between",
    "Cycles",
    "Unused",
  ]);
});

test("a ring is listed, chosen, lit and flown to; choosing it again puts the map back", async () => {
  const light = vi.spyOn(api, "setHighlight");
  const clear = vi.spyOn(api, "clearHighlight");
  const fly = vi.spyOn(api, "flyTo");
  const panel = openTool("Cycles");
  await waitFor(() => expect(within(panel).getByTestId("cycles-summary").textContent).toBe("1 ring of files, the largest with 2 members."));
  const button = within(panel).getByRole("button", { name: /^Ring of 2 files/ });
  fireEvent.click(button);
  await waitFor(() => expect(light).toHaveBeenCalledTimes(1));
  const [label, nodes, tiers] = light.mock.calls[0];
  expect(label).toBe("Cycle of 2 files");
  expect([...nodes].sort()).toEqual([main.id, lib.id].sort());
  expect(tiers).toEqual([0, 0]);
  expect(fly).toHaveBeenCalledTimes(1);
  expect(button.getAttribute("aria-pressed")).toBe("true");
  const members = within(panel).getByRole("list", { name: "Members, in the order of the loop" });
  expect(within(members).getAllByRole("button")).toHaveLength(2);
  fireEvent.click(button);
  await waitFor(() => expect(clear).toHaveBeenCalled());
  expect(within(panel).queryByTestId("cycle-members")).toBeNull();
});

test("folders: none in the mock, and the empty answer says what that means", async () => {
  const panel = openTool("Cycles");
  await waitFor(() => within(panel).getByRole("button", { name: /^Ring of 2 files/ }));
  fireEvent.click(within(panel).getByRole("radio", { name: "Folders" }));
  await waitFor(() => expect(within(panel).getByTestId("cycles-summary").textContent).toMatch(/No folders depend on each other/));
  expect(within(panel).queryByRole("list", { name: "Rings, largest first" })).toBeNull();
});

test("one huge ring: members cut at 20 with Show all, a many-ring list too", async () => {
  const rows = Array.from({ length: 50 }, (_, i) => row(i + 1, { count: i + 1 }));
  const ask = vi.spyOn(api, "listCycles").mockResolvedValue(cyclesFrame(rows, [50]));
  const panel = openTool("Cycles");
  await waitFor(() => expect(within(panel).getByTestId("cycles-summary").textContent).toBe("1 ring of files, the largest with 50 members."));
  fireEvent.click(within(panel).getByRole("button", { name: /^Ring of 50 files, starting at src\/f1.rs/ }));
  const list = await within(panel).findByRole("list", { name: "Members, in the order of the loop" });
  expect(within(list).getAllByRole("button")).toHaveLength(20);
  fireEvent.click(within(panel).getByRole("button", { name: "Show all: 30 more" }));
  expect(within(list).getAllByRole("button")).toHaveLength(50);
  expect(ask).toHaveBeenCalledWith(false, false);

  // 25 rings of 2: the list of rings is cut as well.
  const many = Array.from({ length: 25 }, (_, g) => [row(2 * g + 1, { group: g, count: 1 }), row(2 * g + 2, { group: g, count: 2 })]).flat();
  ask.mockResolvedValue(cyclesFrame(many, Array(25).fill(2)));
  fireEvent.click(within(panel).getByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(within(panel).getByTestId("cycles-summary").textContent).toMatch(/^25 rings/));
  const rings = within(panel).getByRole("list", { name: "Rings, largest first" });
  expect(within(rings).getAllByRole("listitem")).toHaveLength(20);
  fireEvent.click(within(panel).getByRole("button", { name: "Show all: 5 more" }));
  expect(within(rings).getAllByRole("listitem")).toHaveLength(25);
});

test("export all rings, then only the chosen ring's members in loop order", async () => {
  const save = vi.spyOn(api, "exportList");
  vi.spyOn(api, "listCycles").mockResolvedValue(cyclesFrame([
    row(3), row(2, { count: 2 }), row(1, { count: 1 }),
    row(4, { group: 1, count: 1 }), row(5, { group: 1, count: 2 }),
  ], [3, 2]));
  const panel = openTool("Cycles");
  const csv = await within(panel).findByRole("button", { name: "Export CSV" });
  await act(async () => { fireEvent.click(csv); });
  expect(save.mock.calls[0][0]).toEqual({
    name: "cycles", columns: ["ring", "size", "kind", "firstPath", "listedMembers"],
    rows: [[1, 3, "file", "src/f1.rs", 3], [2, 2, "file", "src/f4.rs", 2]],
  });
  fireEvent.click(within(panel).getByRole("button", { name: /^Ring of 3 files/ }));
  const members = within(panel).getByTestId("cycle-members");
  await act(async () => { fireEvent.click(within(members).getByRole("button", { name: "Export JSON" })); });
  expect(save.mock.calls[1][0].rows).toEqual([
    [1, "file", "f1.rs", "src/f1.rs", 1], [1, "file", "f2.rs", "src/f2.rs", 2],
    [1, "file", "f3.rs", "src/f3.rs", ""],
  ]);
});

test("each unused group exports its own files or symbols including folded rows", async () => {
  const save = vi.spyOn(api, "exportList");
  vi.spyOn(api, "listUnused").mockResolvedValue({
    meta: { total: 23, grain: "symbol", includePossible: true,
      summary: { query: "unused", files: 1, symbols: 21, possiblyUnusedFiles: 0, possiblyUnusedSymbols: 1, note: "" } },
    rows: [
      row(1, { level: "unused", count: 42 }),
      ...Array.from({ length: 21 }, (_, i) => row(2 + i, { level: "unused", kind: "symbol", line: i + 1 })),
      row(23, { level: "possiblyUnused", kind: "symbol", line: 6, name: "=a,b" }),
    ],
  });
  const panel = openTool("Unused");
  for (const id of ["unused-files", "unused-symbols", "unused-possibly"]) {
    const group = await within(panel).findByTestId(id);
    await act(async () => { fireEvent.click(within(group).getByRole("button", { name: "Export CSV" })); });
    expect(group.textContent).toContain(`/mock/exports/${id}.csv`);
  }
  expect(save.mock.calls[0][0].rows).toEqual([["unused", "file", "f1.rs", "src/f1.rs", "", 42]]);
  expect(save.mock.calls[1][0].rows).toHaveLength(21);
  expect(save.mock.calls[2][0].rows).toEqual([["possiblyUnused", "symbol", "=a,b", "src/f23.rs", 6, ""]]);
});

test("no cycles, a failed query, and no repository", async () => {
  const ask = vi.spyOn(api, "listCycles").mockResolvedValue(cyclesFrame([], []));
  const panel = openTool("Cycles");
  await waitFor(() => expect(within(panel).getByTestId("cycles-summary").textContent).toMatch(/No files depend on each other in a ring/));
  ask.mockRejectedValue(new ApiFailure({ code: "internal", message: "boom" }));
  fireEvent.click(within(panel).getByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(within(panel).getByRole("alert").textContent).toBe("The cycles could not be found."));
  ask.mockRejectedValue(new ApiFailure({ code: "noRepository", message: "none" }));
  fireEvent.click(within(panel).getByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(within(panel).getByRole("alert").textContent).toBe("Open a repository to use the tools."));
});

test("closing the panel clears what a ring lit", async () => {
  const clear = vi.spyOn(api, "clearHighlight");
  const panel = openTool("Cycles");
  fireEvent.click(await within(panel).findByRole("button", { name: /^Ring of 2 files/ }));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Cycle of 2 files"));
  clear.mockClear();
  cleanup();
  await waitFor(() => expect(clear).toHaveBeenCalled());
});

test("unused: the possibly unused group apart, the note, what is left out; a row selects", async () => {
  const select = vi.spyOn(api, "select");
  const panel = openTool("Unused");
  await waitFor(() => expect(within(panel).getByTestId("unused-possibly")).toBeTruthy());
  expect(within(panel).getByTestId("unused-provisional").textContent).toMatch(/^Provisional\. Found by static analysis/);
  expect(within(panel).getByTestId("unused-left-out").textContent).toMatch(/constants and statics/);
  expect(within(panel).getByTestId("unused-summary").textContent).toBe("Nothing is sure to be unused. Some things are possibly unused, below.");
  const group = within(panel).getByRole("list", { name: "Possibly unused (1)" });
  fireEvent.click(within(group).getByRole("button", { name: `Select ${bold.path}` }));
  expect(select).toHaveBeenCalledWith(bold.id);
  // Repository text is text, never markup.
  expect(panel.querySelector("b")).toBeNull();
});

test("unused: groups over 20 rows show all, and a cut answer says how many are missing", async () => {
  const rows: LinkRow[] = [
    row(1, { level: "unused", count: 30 }),
    ...Array.from({ length: 25 }, (_, i) => row(0x100 + i, { kind: "symbol", level: "unused", line: i + 1, name: `h${i}` })),
  ];
  vi.spyOn(api, "listUnused").mockResolvedValue({
    meta: {
      total: 120_000,
      grain: "symbol",
      includePossible: true,
      summary: { query: "unused", files: 1, possiblyUnusedFiles: 0, symbols: 119_999, possiblyUnusedSymbols: 0, note: "n" },
    },
    rows,
  });
  const panel = openTool("Unused");
  await waitFor(() => expect(within(panel).getByTestId("unused-summary").textContent).toBe("1 unused file and 119,999 unused symbols."));
  expect(within(panel).queryByTestId("unused-possibly")).toBeNull();
  expect(within(panel).getByTestId("export-partial").textContent).toContain("Only results returned");
  const symbols = within(panel).getByRole("list", { name: "Unused symbols (119,999)" });
  expect(within(symbols).getAllByRole("button")).toHaveLength(20);
  fireEvent.click(within(panel).getByRole("button", { name: "Show all: 5 more" }));
  expect(within(symbols).getAllByRole("button")).toHaveLength(25);
  expect(within(panel).getByTestId("unused-cut").textContent).toBe("Showing 26 of 120,000 rows.");
});

test("unused: an empty answer, and a failed query", async () => {
  vi.spyOn(api, "listUnused").mockResolvedValueOnce({
    meta: {
      total: 0,
      grain: "symbol",
      includePossible: true,
      summary: { query: "unused", files: 0, possiblyUnusedFiles: 0, symbols: 0, possiblyUnusedSymbols: 0, note: "n" },
    },
    rows: [],
  });
  const panel = openTool("Unused");
  await waitFor(() => expect(within(panel).getByTestId("unused-summary").textContent).toMatch(/^Nothing is listed as unused/));
  cleanup();
  setLocal({ openTool: null });
  vi.spyOn(api, "listUnused").mockRejectedValue(new ApiFailure({ code: "internal", message: "boom" }));
  const again = openTool("Unused");
  await waitFor(() => expect(within(again).getByRole("alert").textContent).toBe("The unused code could not be found."));
});

// ---- #549 ----

const legendGroup = () => screen.getByRole("group", { name: "Legend" });

test("Clear in the legend un-chooses the ring and drops its members and note", async () => {
  const panel = openTool("Cycles");
  const ring = await within(panel).findByRole("button", { name: /^Ring of 2 files/ });
  fireEvent.click(ring);
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Cycle of 2 files"));
  expect(ring.getAttribute("aria-pressed")).toBe("true");
  expect(within(panel).getByTestId("cycle-lit").textContent).toBe("2 members are lit on the map.");
  fireEvent.click(within(legendGroup()).getByRole("button", { name: /clear/i }));
  await waitFor(() => expect(ring.getAttribute("aria-pressed")).toBe("false"));
  expect(within(panel).queryByTestId("cycle-members")).toBeNull();
  expect(panel.textContent).not.toMatch(/lit on the map/);
});

test("closing Tools leaves a search set kept after the ring was lit", async () => {
  const clear = vi.spyOn(api, "clearHighlight");
  const panel = openTool("Cycles");
  fireEvent.click(await within(panel).findByRole("button", { name: /^Ring of 2 files/ }));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Cycle of 2 files"));
  noteLit("Search: main");
  await act(() => api.setHighlight("Search: main", [main.id], [0]));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: main"));
  clear.mockClear();
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  await waitFor(() => expect(screen.queryByLabelText("Tool panel")).toBeNull());
  expect(clear).not.toHaveBeenCalled();
  expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: main");
});

test("Esc with the focus inside the Tools or the Lenses panel closes it and focuses its rail button", async () => {
  const panel = openTool("Cycles");
  const radio = within(panel).getByRole("radio", { name: "Files" });
  radio.focus();
  fireEvent.keyDown(radio, { key: "Escape" });
  await waitFor(() => expect(screen.queryByLabelText("Tool panel")).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Tools" }));

  fireEvent.click(screen.getByRole("button", { name: "Lenses" }));
  const lenses = screen.getByLabelText("Tool panel");
  const first = (await within(lenses).findAllByRole("radio"))[0];
  first.focus();
  fireEvent.keyDown(first, { key: "Escape" });
  await waitFor(() => expect(screen.queryByLabelText("Tool panel")).toBeNull());
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Lenses" }));
});

test("wording: no unexplained term, no feature that is not built, the reason once", async () => {
  const cycles = openTool("Cycles");
  fireEvent.click(await within(cycles).findByRole("button", { name: /^Ring of 2 files/ }));
  await waitFor(() => expect(within(cycles).getByTestId("cycle-members")).toBeTruthy());
  expect(cycles.textContent).not.toMatch(/focus path/);
  cleanup();
  setLocal({ openTool: null });
  const unused = openTool("Unused");
  await waitFor(() => expect(within(unused).getByTestId("unused-possibly")).toBeTruthy());
  const possibly = within(unused).getByTestId("unused-possibly").textContent ?? "";
  expect(possibly).not.toMatch(/Possible connection/);
  // The back end's note says what is never listed; the panel's own line adds only the rest.
  const note = within(unused).getByTestId("unused-provisional").textContent ?? "";
  const out = within(unused).getByTestId("unused-left-out").textContent ?? "";
  expect(note).toMatch(/entry-named files/);
  expect(out).not.toMatch(/entry|test files|exported/);
});

test("the Cycles panel does not say connections are not found while it lists a ring", async () => {
  const panel = openTool("Cycles");
  await within(panel).findByRole("button", { name: /^Ring of 2 files/ });
  expect(atlasStore.getState().mirror?.links.phase).toBe("off");
  expect(within(panel).queryByTestId("cycles-links")).toBeNull();
});

test("links-many mock gives the shapes of a real index (#549)", async () => {
  const { createMockLinks } = await import("../api/mock/links");
  const { cyclesOf, unusedOf } = await import("./cycles");
  const nodes = scenarios["links-many"].nodes;
  const links = createMockLinks(() => nodes, () => true, () => true);
  const files = cyclesOf(await links.listCycles(false, false));
  expect(files.map((c) => c.size)).toEqual([12, 7, 4, 2]);
  // A loop is a short subset of its ring: some members are only "also in the ring".
  expect(files[0].members.filter((m) => m.count > 0)).toHaveLength(9);
  const folders = cyclesOf(await links.listCycles(true, false));
  expect(folders.length).toBeGreaterThanOrEqual(2);
  expect(folders.every((c) => c.members.every((m) => m.kind === "module" && (m.path ?? "").includes("/")))).toBe(true);
  const unused = unusedOf(await links.listUnused(true))!;
  expect(unused.possibly.length).toBeGreaterThan(20);
  expect(unused.note.toLowerCase().split("provisional").length - 1).toBe(1);
  // Every row can be selected: its id is a node of the scenario.
  const ids = new Set(nodes.map((n) => n.id));
  for (const r of [...unused.files, ...unused.symbols, ...unused.possibly]) expect(ids.has(r.id)).toBe(true);
  expect(unused.symbols[0].name).toContain("::");
});

// ---- #577 ----

test("a ring with no member on the map says why nothing is lit", async () => {
  const rows = [row(101, { count: 1 }), row(102, { count: 2 }), row(103, { count: 3 })];
  vi.spyOn(api, "listCycles").mockResolvedValue(cyclesFrame(rows, [3]));
  const panel = openTool("Cycles");
  fireEvent.click(await within(panel).findByRole("button", { name: /^Ring of 3 files/ }));
  await waitFor(() => expect(within(panel).getByTestId("cycle-lit").textContent).toBe("0 members are lit on the map. 3 not on the map, so nothing is lit."));
});

test("Esc with the focus on the Tools rail button closes the open panel", async () => {
  openTool("Cycles");
  const button = screen.getByRole("button", { name: "Tools" });
  button.focus();
  fireEvent.keyDown(button, { key: "Escape" });
  await waitFor(() => expect(screen.queryByLabelText("Tool panel")).toBeNull());
  expect(document.activeElement).toBe(button);
});

test("the Unused note and the links-off sentence are whole sentences", async () => {
  vi.spyOn(api, "listUnused").mockResolvedValueOnce({
    meta: { total: 0, grain: "symbol", includePossible: true, summary: { query: "unused", files: 0, possiblyUnusedFiles: 0, symbols: 0, possiblyUnusedSymbols: 0, note: "" } },
    rows: [],
  });
  const panel = openTool("Unused");
  await waitFor(() => expect(within(panel).getByTestId("unused-summary")).toBeTruthy());
  expect(within(panel).getByTestId("unused-provisional").textContent).toBe(
    "Provisional. These lists may be wrong until the app knows which files are entry points.",
  );
});
