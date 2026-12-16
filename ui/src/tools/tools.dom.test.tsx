// The Tools panel and Blast radius (#449) against the mock backend's small
// repository: main.rs, lib.rs and "<b>not bold</b>.rs". In the mock, lib.rs
// calls main.rs, and main.rs uses a type of the third file through a
// Possible edge only (ui/src/api/mock/links.ts).
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { App } from "../App";
import { api } from "../api/client";
import { ApiFailure } from "../api/backend";
import { scenarios } from "../api/mock/fixture";
import { noteLit } from "../state/litSet";
import { atlasStore, connect, setLocal } from "../state/store";
import { DEFAULT_CONFIG } from "../shell";

const [main, lib, bold] = scenarios.small.nodes;

async function select(id: string | null) {
  await act(() => (id ? api.select(id) : api.clearSelection()));
  await waitFor(() => expect(atlasStore.getState().mirror?.selection?.id ?? null).toBe(id));
}

/** Opens the Tools panel; a tool runs only when it is picked, so this picks Blast radius unless told not to. */
function openTools(pick = true) {
  render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  const panel = screen.getByLabelText("Tool panel");
  if (pick) fireEvent.click(within(panel).getByRole("radio", { name: "Blast radius" }));
  return panel;
}

const summary = () => screen.getByTestId("blast-answer").querySelector(".blast-summary")?.textContent;

beforeEach(async () => {
  setLocal({ shell: { ...DEFAULT_CONFIG }, openTool: null });
  await connect(api, atlasStore);
  await waitFor(() => expect(atlasStore.getState().mirror?.repo).toBeTruthy());
  await select(null);
});
afterEach(async () => {
  cleanup();
  vi.restoreAllMocks();
  setLocal({ openTool: null });
  await act(() => api.clearHighlight());
});

test("Tools opens with nothing picked, asks nothing and lights nothing, even with a selection (#542)", async () => {
  const ask = vi.spyOn(api, "getBlastRadius");
  const light = vi.spyOn(api, "setHighlight");
  await select(main.id);
  const panel = openTools(false);
  const pick = within(panel).getByRole("radiogroup", { name: "Tool" });
  expect(within(pick).getByRole("radio", { name: "Blast radius" })).toHaveProperty("checked", false);
  expect(within(panel).getByTestId("tools-choose")).toBeTruthy();
  expect(within(panel).queryByTestId("blast-answer")).toBeNull();
  await act(() => new Promise((r) => setTimeout(r, 50)));
  expect(ask).not.toHaveBeenCalled();
  expect(light).not.toHaveBeenCalled();
  expect(atlasStore.getState().mirror?.highlight ?? null).toBeNull();
  // Picking the tool runs it.
  fireEvent.click(within(pick).getByRole("radio", { name: "Blast radius" }));
  await waitFor(() => expect(ask).toHaveBeenCalledWith(main.id, 2, false));
});

test("the legend names what the Blast radius lit: the selection and what depends on it (#542)", async () => {
  await select(main.id);
  openTools();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Blast radius: main.rs and what depends on it, depth 2"));
});

test("the rail has Tools after Lenses; Blast radius is picked and asks for a selection", () => {
  const panel = openTools();
  const rail = screen.getByRole("navigation", { name: "Tool rail" });
  expect(within(rail).getAllByRole("button").map((b) => b.textContent)).toEqual(["Lenses", "Tools"]);
  expect(atlasStore.getState().local.openTool).toBe("tools");
  expect(within(panel).getByRole("heading", { level: 2 }).textContent).toBe("Tools");
  const pick = within(panel).getByRole("radiogroup", { name: "Tool" });
  expect(within(pick).getByRole("radio", { name: "Blast radius" })).toHaveProperty("checked", true);
  const depth = within(panel).getByRole("radiogroup", { name: "Depth" });
  const radios = within(depth).getAllByRole("radio");
  expect(radios.map((r) => (r as HTMLInputElement).value)).toEqual(["1", "2", "3", "4", "5"]);
  expect(within(depth).getByRole("radio", { name: "2 layers" })).toHaveProperty("checked", true);
  expect(within(panel).getByRole("checkbox", { name: "Include Possible connections" })).toHaveProperty("checked", false);
  expect(within(panel).getByText(/Select a file, symbol or folder/)).toBeTruthy();
});

test("a file's blast radius: counts, grain, rows, and the map lit by depth", async () => {
  const light = vi.spyOn(api, "setHighlight");
  const ask = vi.spyOn(api, "getBlastRadius");
  await select(main.id);
  const panel = openTools();
  await waitFor(() => expect(summary()).toBe("1 file in 1 district depends on this, within 2 layers."));
  expect(ask).toHaveBeenLastCalledWith(main.id, 2, false);
  expect(within(panel).getByTestId("blast-grain").textContent).toBe(
    "Between files: every connection followed joins two files. Found by static analysis, so some real dependants may be missing. Possible connections left out.",
  );
  const byDepth = within(panel).getByRole("list", { name: "By depth" });
  expect(within(byDepth).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Direct1"]);
  const direct = within(panel).getByRole("list", { name: "Direct" });
  expect(within(direct).getByRole("button", { name: `Fly to ${lib.path}` })).toBeTruthy();
  // The selected file and its direct dependant, both at the brightest tier.
  await waitFor(() =>
    expect(light).toHaveBeenLastCalledWith("Blast radius: main.rs and what depends on it, depth 2", [main.id, lib.id], [0, 0]),
  );
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Blast radius: main.rs and what depends on it, depth 2"));
});

test("Possible and depth change the answer; deeper layers light dimmer", async () => {
  const light = vi.spyOn(api, "setHighlight");
  const clear = vi.spyOn(api, "clearHighlight");
  await select(bold.id);
  const panel = openTools();
  await waitFor(() => expect(summary()).toBe("Nothing depends on this, within 2 layers."));
  expect(light).not.toHaveBeenCalled();
  // Only a Possible edge points at it.
  fireEvent.click(within(panel).getByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(summary()).toBe("2 files in 1 district depend on this, within 2 layers."));
  expect(within(panel).getByTestId("blast-grain").textContent).toMatch(/Possible connections included\.$/);
  const byDepth = within(panel).getByRole("list", { name: "By depth" });
  expect(within(byDepth).getAllByRole("listitem").map((li) => li.textContent)).toEqual(["Direct1", "Depth 21"]);
  await waitFor(() =>
    expect(light).toHaveBeenLastCalledWith(
      "Blast radius: <b>not bold</b>.rs and what depends on it, depth 2",
      [bold.id, main.id, lib.id],
      [0, 0, 1],
    ),
  );
  // Depth 1: direct dependants only.
  fireEvent.click(within(panel).getByRole("radio", { name: "1, direct dependants only" }));
  await waitFor(() => expect(summary()).toBe("1 file in 1 district depends on this, directly."));
  await waitFor(() =>
    expect(light).toHaveBeenLastCalledWith("Blast radius: <b>not bold</b>.rs and what depends on it, depth 1", [bold.id, main.id], [0, 0]),
  );
  // Repository text is text, never markup.
  expect(panel.querySelector("b")).toBeNull();
  // Possible off again: nothing depends on it, and what was lit is cleared.
  clear.mockClear();
  fireEvent.click(within(panel).getByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(summary()).toBe("Nothing depends on this directly."));
  await waitFor(() => expect(clear).toHaveBeenCalled());
});

test("rows fly to their file without changing the selection; closing the panel clears the light", async () => {
  const fly = vi.spyOn(api, "flyTo");
  const clear = vi.spyOn(api, "clearHighlight");
  await select(main.id);
  const panel = openTools();
  const row = await within(panel).findByRole("button", { name: `Fly to ${lib.path}` });
  fireEvent.click(row);
  expect(fly).toHaveBeenCalledWith({ node: lib.id });
  expect(atlasStore.getState().mirror?.selection?.id).toBe(main.id);
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight).toBeTruthy());
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  expect(screen.queryByLabelText("Tool panel")).toBeNull();
  expect(clear).toHaveBeenCalled();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight ?? null).toBeNull());
});

test("a new selection asks again, and clearing it clears the light", async () => {
  const ask = vi.spyOn(api, "getBlastRadius");
  await select(main.id);
  openTools();
  await waitFor(() => expect(summary()).toMatch(/^1 file/));
  await select(lib.id);
  await waitFor(() => expect(ask).toHaveBeenLastCalledWith(lib.id, 2, false));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Blast radius: lib.rs and what depends on it, depth 2"));
  await select(null);
  await waitFor(() => expect(screen.getByText(/Select a file, symbol or folder/)).toBeTruthy());
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight ?? null).toBeNull());
});

test("a failed query says so", async () => {
  vi.spyOn(api, "getBlastRadius").mockRejectedValue(new ApiFailure({ code: "noRepository", message: "x" }));
  await select(main.id);
  const panel = openTools();
  expect((await within(panel).findByRole("alert")).textContent).toBe("Open a repository to use the tools.");
});

test("an answer that arrives after the panel closed lights nothing", async () => {
  let answer: (f: Awaited<ReturnType<typeof api.getBlastRadius>>) => void = () => {};
  const real = api.getBlastRadius.bind(api);
  const frame = await real(main.id, 2, false);
  vi.spyOn(api, "getBlastRadius").mockImplementation(() => new Promise((r) => (answer = r)));
  const light = vi.spyOn(api, "setHighlight");
  await select(main.id);
  openTools();
  await waitFor(() => expect(api.getBlastRadius).toHaveBeenCalled());
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  await act(async () => answer(frame));
  expect(light).not.toHaveBeenCalled();
});

test("while a new selection loads, the old node's answer is not shown; a cut answer says so", async () => {
  await select(main.id);
  const panel = openTools();
  await waitFor(() => expect(summary()).toMatch(/^1 file/));
  const real = api.getBlastRadius.bind(api);
  const frame = await real(main.id, 2, false);
  vi.spyOn(api, "getBlastRadius").mockImplementation(() => new Promise(() => {}));
  await select(lib.id);
  await waitFor(() => expect(within(panel).queryByTestId("blast-answer")).toBeNull());
  expect(within(panel).getByText("Following the connections…")).toBeTruthy();
  // As Rust does past 100,000 rows: the total is larger than the rows sent.
  vi.mocked(api.getBlastRadius).mockResolvedValue({ ...frame, meta: { ...frame.meta, total: 5 } });
  await select(main.id);
  expect((await within(panel).findByTestId("blast-partial")).textContent).toBe(
    "Only the first 1 files are lit on the map.",
  );
});

test("closing the panel leaves a set the search kept (#518)", async () => {
  const clear = vi.spyOn(api, "clearHighlight");
  // Panel opened and closed without a selection: never lit anything.
  noteLit("Search: kept");
  await act(() => api.setHighlight("Search: kept", [main.id], [0]));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: kept"));
  openTools();
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  expect(screen.queryByLabelText("Tool panel")).toBeNull();
  expect(clear).not.toHaveBeenCalled();
  expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: kept");
});

test("blast radius lit, then search keeps a set: closing the panel leaves the search's set (#518)", async () => {
  const clear = vi.spyOn(api, "clearHighlight");
  await select(main.id);
  openTools();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Blast radius: main.rs and what depends on it, depth 2"));
  noteLit("Search: kept");
  await act(() => api.setHighlight("Search: kept", [lib.id], [0]));
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: kept"));
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  expect(clear).not.toHaveBeenCalled();
  expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: kept");
});

test("closing the panel right after another writer lit does not clear that set (#518)", async () => {
  const clear = vi.spyOn(api, "clearHighlight");
  await select(main.id);
  openTools();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Blast radius: main.rs and what depends on it, depth 2"));
  // The search writes; the panel closes before the mirror has caught up.
  noteLit("Search: x");
  void api.setHighlight("Search: x", [lib.id], [0]);
  fireEvent.click(screen.getByRole("button", { name: "Tools" }));
  expect(clear).not.toHaveBeenCalled();
  await waitFor(() => expect(atlasStore.getState().mirror?.highlight?.label).toBe("Search: x"));
});

test("Export CSV and JSON write the listed files; cancelling says nothing; a refusal is shown", async () => {
  const exportList = vi.spyOn(api, "exportList");
  await select(bold.id);
  const panel = openTools();
  fireEvent.click(await within(panel).findByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(summary()).toBe("2 files in 1 district depend on this, within 2 layers."));
  const group = within(panel).getByRole("group", { name: "Export this list" });

  fireEvent.click(within(group).getByRole("button", { name: "Export CSV" }));
  await waitFor(() =>
    expect(screen.getByTestId("export-status").textContent).toBe("Saved 2 rows to /mock/exports/blast-radius.csv."),
  );
  const [table, format] = exportList.mock.calls[0];
  expect(format).toBe("csv");
  expect(table.name).toBe("blast-radius");
  expect(table.columns).toEqual(["depth", "name", "path"]);
  // Nearest layer first; names and paths as the repository has them.
  expect(table.rows.map((r) => r[0])).toEqual([1, 2]);
  expect(table.rows.map((r) => r[2])).toEqual([main.path, lib.path]);

  fireEvent.click(within(group).getByRole("button", { name: "Export JSON" }));
  await waitFor(() => expect(exportList).toHaveBeenCalledTimes(2));
  expect(exportList.mock.calls[1][1]).toBe("json");

  // The user closes the dialog: nothing to say.
  exportList.mockResolvedValueOnce(null);
  fireEvent.click(within(group).getByRole("button", { name: "Export CSV" }));
  await waitFor(() => expect(screen.getByTestId("export-status").textContent).toBe(""));

  exportList.mockRejectedValueOnce(new ApiFailure({ code: "refused", message: "that path is a folder" }));
  fireEvent.click(within(group).getByRole("button", { name: "Export JSON" }));
  expect((await within(panel).findByRole("alert")).textContent).toBe("that path is a folder");
});

test("focus stays on the pressed export button while a save is pending and after it settles; failure has the error look", async () => {
  let settle: (v: null) => void = () => {};
  const exportList = vi.spyOn(api, "exportList").mockImplementationOnce(() => new Promise((r) => (settle = r)));
  await select(bold.id);
  const panel = openTools();
  fireEvent.click(await within(panel).findByRole("checkbox", { name: "Include Possible connections" }));
  const csv = await within(panel).findByRole("button", { name: "Export CSV" });
  csv.focus();
  fireEvent.click(csv);
  expect(csv.getAttribute("aria-disabled")).toBe("true");
  expect(document.activeElement).toBe(csv);
  fireEvent.click(csv); // ignored while pending
  expect(exportList).toHaveBeenCalledTimes(1);
  settle(null);
  await waitFor(() => expect(csv.getAttribute("aria-disabled")).toBe("false"));
  expect(document.activeElement).toBe(csv);

  exportList.mockRejectedValueOnce(new Error("x"));
  fireEvent.click(within(panel).getByRole("button", { name: "Export JSON" }));
  const alert = await within(panel).findByRole("alert");
  expect(alert.className).toContain("is-error");
  expect(document.activeElement).toBe(within(panel).getByRole("button", { name: "Export JSON" }));
});

test("the export buttons are not there while nothing is listed", async () => {
  await select(main.id);
  const panel = openTools();
  await waitFor(() => expect(summary()).toBeTruthy());
  fireEvent.click(within(panel).getByRole("radio", { name: "1, direct dependants only" }));
  await select(bold.id);
  await waitFor(() => expect(summary()).toBe("Nothing depends on this directly."));
  expect(within(panel).queryByRole("group", { name: "Export this list" })).toBeNull();
});

test("the export status goes when another file is selected", async () => {
  await select(bold.id);
  const panel = openTools();
  fireEvent.click(await within(panel).findByRole("checkbox", { name: "Include Possible connections" }));
  await waitFor(() => expect(summary()).toBe("2 files in 1 district depend on this, within 2 layers."));
  fireEvent.click(within(panel).getByRole("button", { name: "Export CSV" }));
  await waitFor(() => expect(screen.getByTestId("export-status").textContent).toMatch(/^Saved 2 rows/));
  await select(lib.id);
  await waitFor(() => expect(screen.queryByTestId("export-status")?.textContent ?? "").toBe(""));
});

test("Esc on another rail button leaves the Tools panel open; on its own button it closes (#606)", () => {
  openTools();
  const rail = screen.getByRole("navigation", { name: "Tool rail" });
  fireEvent.keyDown(within(rail).getByRole("button", { name: "Lenses" }), { key: "Escape" });
  expect(atlasStore.getState().local.openTool).toBe("tools");
  fireEvent.keyDown(within(rail).getByRole("button", { name: "Tools" }), { key: "Escape" });
  expect(atlasStore.getState().local.openTool).toBeNull();
});
