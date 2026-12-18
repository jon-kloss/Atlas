import { act, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { api, type Links } from "../api/client";
import { SMALL_NODES } from "../api/mock/fixture";
import { createMockLinks } from "../api/mock/links";
import { EMPTY_SNAPSHOT } from "../state/reduce";
import { atlasStore } from "../state/store";
import { litFiles, noteLit } from "../state/litSet";
import { nameLight } from "../search/kept";
import { fileLookup } from "./relationships";
import { blocks as t } from "../strings/blocks";
import { useFlow } from "./Flows";
import { layoutCity } from "./geometry";
import { InvestigationPanel, useInvestigation } from "./Investigation";

const mock = createMockLinks(() => SMALL_NODES, () => true);
const city = layoutCity(SMALL_NODES.map((n) => ({ id: n.id, path: n.path!, value: 1 })));
const [a, b] = SMALL_NODES;

function phase(phase: Links["phase"], generation: number) {
  const links = { ...EMPTY_SNAPSHOT.links, phase, generation };
  act(() => atlasStore.setState({ mirror: { ...EMPTY_SNAPSHOT, links } }));
}

afterEach(() => { vi.restoreAllMocks(); });

test("kept symbol hits light their mapped file while retaining native symbol IDs", () => {
  const id = "0000000000001111";
  const light = nameLight([{ id, kind: "symbol", text: "run", field: "name", tier: "exact", matched: [], path: a.path, rank: null }]);
  expect(light.nodes).toEqual([id]);
  try {
    noteLit("symbols", light);
    expect(litFiles("symbols", fileLookup(city))).toEqual(new Set([a.id]));
    expect(litFiles("others", fileLookup(city))).toEqual(new Set());
  } finally {
    noteLit(null);
  }
});

test("Ask waits for connections and refreshes graph answers after changes", async () => {
  phase("off", 0);
  const read = vi.spyOn(api, "getBlastRadius").mockImplementation(mock.getBlastRadius);
  const { result } = renderHook(() => useInvestigation("mock", city, city.byId.get(a.id), vi.fn()));
  act(() => result.current.submit({ action: "dependants" }));
  phase("resolving", 1);
  expect(result.current.answer.title).toBe(t.linksOff);
  expect(read).not.toHaveBeenCalled();
  phase("ready", 2);
  await waitFor(() => expect(result.current.answer.items).toHaveLength(1));
  phase("updating", 2);
  expect(result.current.answer.title).toBe(t.linksUpdating);
  expect(result.current.answer.items).toHaveLength(0);
  phase("ready", 3);
  await waitFor(() => expect(result.current.answer.items).toHaveLength(1));
  expect(read).toHaveBeenCalledTimes(2);
  expect(read).toHaveBeenLastCalledWith(a.id, 1, false);
});

test("Debug does not reopen a resolved problems list when another problem appears", async () => {
  const count = (parseProblems: number) => act(() => {
    atlasStore.setState({ mirror: { ...EMPTY_SNAPSHOT, index: { ...EMPTY_SNAPSHOT.index, parseProblems } } });
  });
  const read = vi.spyOn(api, "listParseProblems").mockResolvedValue({
    meta: { total: 1, valueUnit: "" },
    rows: [{ id: a.id, kind: "file", name: a.path!, value: 0, flags: 1 }],
  });
  count(1);
  const { result } = renderHook(() => useInvestigation("mock", city, undefined, vi.fn()));
  render(<InvestigationPanel page="Debug" state={result.current} pick={vi.fn()} path={[]} file={null} />);
  fireEvent.click(screen.getByRole("button", { name: "1 parse problem" }));
  await screen.findByRole("button", { name: "Export CSV" });
  count(0);
  expect(screen.queryByTestId("problems-list")).toBeNull();
  count(1);
  expect(screen.getByRole("button", { name: "1 parse problem" }).getAttribute("aria-expanded")).toBe("false");
  expect(read).toHaveBeenCalledTimes(1);
});

test("Flows never selects after close or resets a visited step on a graph refresh", async () => {
  phase("resolving", 1);
  const read = vi.spyOn(api, "getPathsBetween").mockImplementation(mock.getPathsBetween);
  const select = vi.fn();
  const { result, rerender } = renderHook((open: boolean) => useFlow(city, open, select), { initialProps: true });
  act(() => {
    result.current.source(a.path!);
    result.current.target(b.path!);
  });
  act(() => result.current.trace());
  expect(read).not.toHaveBeenCalled();
  expect(result.current.message).toBe(t.linksOff);
  rerender(false);
  phase("ready", 2);
  await waitFor(() => expect(result.current.path).toHaveLength(2));
  rerender(true);
  expect(select).not.toHaveBeenCalled();
  act(() => result.current.visit(1));
  phase("ready", 3);
  await waitFor(() => expect(result.current.path).toHaveLength(2));
  expect(read).toHaveBeenCalledTimes(2);
  expect(result.current.step).toBe(1);
  expect(select).toHaveBeenCalledExactlyOnceWith(b.id);
});
