import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { api, type Links } from "../api/client";
import { SMALL_NODES } from "../api/mock/fixture";
import { createMockLinks } from "../api/mock/links";
import { EMPTY_SNAPSHOT } from "../state/reduce";
import { atlasStore } from "../state/store";
import { blocks as t } from "../strings/blocks";
import { layoutCity } from "./geometry";
import { useInvestigation } from "./Investigation";
import { parseQuestion } from "./questions";

const mock = createMockLinks(() => SMALL_NODES, () => true);
const [first, second] = SMALL_NODES;
const rows = SMALL_NODES.map((n) => ({ id: n.id, path: n.path!, value: 1 }));
const city = layoutCity(rows);
const selected = city.byId.get(first.id);

function phase(phase: Links["phase"], generation: number) {
  const links = { ...EMPTY_SNAPSHOT.links, phase, generation };
  act(() => atlasStore.setState({ mirror: { ...EMPTY_SNAPSHOT, links } }));
}

function setup() {
  phase("ready", 1);
  const select = vi.fn();
  const hook = renderHook(
    ({ open, map }) => useInvestigation("mock", map, selected, vi.fn(), { open, partial: false, select }),
    { initialProps: { open: true, map: city } },
  );
  return { ...hook, select };
}

afterEach(() => { vi.restoreAllMocks(); });

test("explicit targets override the selection and ambiguous questions require a choice", async () => {
  const read = vi.spyOn(api, "getBlastRadius").mockImplementation(mock.getBlastRadius);
  const { result, select, rerender } = setup();
  const map = layoutCity([...rows, { id: "0000000000001234", path: "test/lib.rs", value: 1 }]);
  rerender({ open: true, map });
  act(() => result.current.submit(parseQuestion("What imports lib.rs?")));
  await waitFor(() => expect(result.current.answer.items).toHaveLength(2));
  expect(result.current.answer.choose?.action).toBe("dependants");
  expect(read).not.toHaveBeenCalled();
  expect(select).not.toHaveBeenCalled();
  act(() => result.current.submit(parseQuestion("What depends on src/lib.rs?")));
  await waitFor(() => expect(select).toHaveBeenCalledExactlyOnceWith(second.id));
  expect(read).toHaveBeenCalledExactlyOnceWith(second.id, 1, false);
  expect(result.current.answer.activity).toBe(t.checkedIncoming);
  act(() => result.current.submit(parseQuestion("What depends on missing.rs?")));
  await waitFor(() => expect(result.current.answer.title).toBe(t.notMapped("missing.rs")));
  expect(select).toHaveBeenCalledTimes(1);
  expect(read).toHaveBeenCalledTimes(1);
});

test("a sole dependant moves the camera once even when the links refresh", async () => {
  vi.spyOn(api, "getBlastRadius").mockImplementation(mock.getBlastRadius);
  const { result, select } = setup();
  act(() => result.current.submit(parseQuestion("What depends on this?")));
  await waitFor(() => expect(select).toHaveBeenCalledExactlyOnceWith(second.id));
  phase("updating", 1);
  expect(result.current.answer.items).toHaveLength(0);
  phase("ready", 2);
  await waitFor(() => expect(result.current.answer.items).toHaveLength(1));
  expect(select).toHaveBeenCalledTimes(1);
});

test("a sole symbol visits its mapped file and keeps the symbol as evidence", async () => {
  const symbol = "0000000000000999";
  vi.spyOn(api, "searchNames").mockResolvedValue({
    query: "Counter", cancelled: false, total: 1, truncated: false, totalCapped: false, ms: null,
    hits: [{ id: symbol, kind: "symbol", text: "Counter", field: "name", matched: [],
      path: second.path, tier: "exact", rank: null }],
  });
  const { result, select } = setup();
  act(() => result.current.submit(parseQuestion("Where is Counter?")));
  await waitFor(() => expect(select).toHaveBeenCalledExactlyOnceWith(second.id));
  expect(result.current.answer.items[0].id).toBe(symbol);
});

for (const interruption of ["dismiss", "replace", "refresh"]) {
  test(`a pending lookup cannot redirect after ${interruption}`, async () => {
    let finish!: () => void;
    const gate = new Promise<void>((done) => { finish = done; });
    vi.spyOn(api, "getBlastRadius").mockImplementation(async (...args) => {
      await gate;
      return mock.getBlastRadius(...args);
    });
    const { result, rerender, select } = setup();
    act(() => result.current.submit({ action: "dependants" }));
    expect(result.current.checking).toBe(true);
    expect(result.current.answer.title).toBe(t.askLinks);
    if (interruption === "dismiss") {
      rerender({ open: false, map: city });
      rerender({ open: true, map: city });
    } else if (interruption === "replace") {
      act(() => result.current.submit({ action: "limits" }));
    } else {
      rerender({ open: true, map: layoutCity(rows) });
    }
    await act(async () => { finish(); });
    await waitFor(() => expect(result.current.checking).toBe(false));
    if (interruption === "replace") expect(result.current.answer.title).toBe(t.limits);
    if (interruption === "refresh") expect(result.current.answer.items).toHaveLength(0);
    expect(select).not.toHaveBeenCalled();
  });
}
