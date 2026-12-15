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
