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
  const initialProps: { open: boolean; map: typeof city; clear?: boolean } = { open: true, map: city };
  const hook = renderHook(
    ({ open, map, clear }: typeof initialProps) =>
      useInvestigation("mock", map, clear ? undefined : selected, vi.fn(), { open, partial: false, select }),
    { initialProps },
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
  expect(result.current.answer.title).toBe("1 direct dependant of src/lib.rs");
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
  expect(result.current.answer.title).toBe("1 match in the name index for “Counter”");
});

test("a partial file name cannot silently become a query target", async () => {
  const read = vi.spyOn(api, "getBlastRadius").mockImplementation(mock.getBlastRadius);
  const { result, select, rerender } = setup();
  const map = layoutCity([{ id: second.id, path: "src/main.rs.bak", value: 1 }]);
  rerender({ open: true, map });
  act(() => result.current.submit(parseQuestion("What depends on src/main.rs?")));
  await waitFor(() => expect(result.current.answer.title).toBe(t.notMapped("src/main.rs")));
  act(() => result.current.submit(parseQuestion("What imports main?")));
  await waitFor(() => expect(result.current.answer.choose?.action).toBe("dependants"));
  expect(read).not.toHaveBeenCalled();
  expect(select).not.toHaveBeenCalled();
});

test("an unresolved file in an imports question cannot query the current selection", async () => {
  const read = vi.spyOn(api, "getConnections").mockImplementation(mock.getConnections);
  const { result, select } = setup();
  act(() => result.current.submit(parseQuestion("What are the imports of missing.rs?")));
  await waitFor(() => expect(result.current.answer.title).toBe(t.notMapped("missing.rs")));
  expect(read).not.toHaveBeenCalled();
  expect(select).not.toHaveBeenCalled();
});

test("drafting a question keeps completed evidence for notes and Share until invalidated", async () => {
  vi.spyOn(api, "getBlastRadius").mockImplementation(mock.getBlastRadius);
  const { result } = setup();
  act(() => result.current.submit({ action: "dependants" }));
  await waitFor(() => expect(result.current.answer.items).toHaveLength(1));
  const answer = result.current.answer;
  act(() => result.current.ask("Write this down"));
  act(() => result.current.submit(parseQuestion(result.current.question)));
  expect(result.current.note).toBe(answer.title);
  expect(result.current.evidence.items).toEqual(answer.items);
  act(() => {
    result.current.ask(t.suggestions.note);
    result.current.submit({ action: "note" });
  });
  expect(result.current.evidence.items).toEqual(answer.items);
  phase("updating", 1);
  expect(result.current.evidence.items).toHaveLength(0);
});

test("editing a completed question clears its result and highlighted evidence", async () => {
  const { result } = setup();
  act(() => result.current.submit({ action: "largest" }));
  await waitFor(() => expect(result.current.answer.items).toHaveLength(rows.length));
  act(() => result.current.ask("new question"));
  expect(result.current.answer.items).toHaveLength(0);
  expect(result.current.answer.title).toBe("");
});

for (const interruption of ["dismiss", "replace", "refresh", "edit", "back", "clear"]) {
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
    } else if (interruption === "clear") {
      rerender({ open: true, map: city, clear: true });
    } else if (interruption === "edit") {
      act(() => result.current.ask("another question"));
    } else if (interruption === "back") {
      act(() => result.current.cancelNavigation());
    } else if (interruption === "replace") {
      act(() => result.current.submit({ action: "limits" }));
    } else {
      rerender({ open: true, map: layoutCity(rows) });
    }
    await act(async () => { finish(); });
    await waitFor(() => expect(result.current.checking).toBe(false));
    if (interruption === "replace") expect(result.current.answer.title).toBe(t.limits);
    if (interruption === "edit") expect(result.current.answer.title).toBe("");
    if (interruption === "refresh") expect(result.current.answer.items).toHaveLength(0);
    expect(select).not.toHaveBeenCalled();
  });
}
