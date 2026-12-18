// The search box (#466): opening with the shortcut, grouping and "show all",
// moving with the keys and previewing, Enter, stale answers, names that look
// like HTML, the later-milestone prefixes, landmarks and recent searches.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createApi, type Api, type NameAnswer, type NameHit } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import { applyEvent } from "../state/reduce";
import { atlasStore, createAtlasStore } from "../state/store";
import { forgetLastQuery, SearchBox, SearchButton, SearchKey, useSearchReselect } from "./SearchBox";
import { useSelection } from "../state/selectors";
import type { KeyValue } from "./recent";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const id = (n: number) => n.toString(16).padStart(16, "0");
const previews = () => (globalThis as { __atlasPreviewCalls?: { node: string | null; restore: boolean }[] }).__atlasPreviewCalls ?? [];

function memory(): KeyValue & { data: Map<string, string> } {
  const data = new Map<string, string>();
  return { data, getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v) };
}

async function settle(ms = 20) {
  await act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });
}

async function open(scenario = "small", storage = memory(), refocus = () => {}) {
  const api = createApi(createMockBackend(scenario));
  held.api = api;
  // This file tests names (#466): the topic rows of a plain word (#485) are tested in SearchResults.dom.test.tsx and arrive on their own timing.
  vi.spyOn(api, "searchTopic").mockImplementation(async (query) => ({ query, topic: null, hits: [], counts: { strong: 0, likely: 0, mentioned: 0 }, cancelled: false, truncated: false, total: 0, totalCapped: false, notes: [], ms: 1 }));
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await settle(30);
  function Search() {
    const onCommit = useSearchReselect(useSelection()?.id, refocus);
    return <SearchBox storage={storage} onCommit={onCommit} />;
  }
  render(
    <>
      <SearchKey />
      <Search />
    </>,
  );
  await settle();
  return { api, storage };
}

const field = () => screen.getByRole("combobox", { name: /search files/i });
const list = () => screen.getByRole("listbox", { name: "Search results" });
const options = () => within(list()).queryAllByRole("option");
const groupNames = () => within(list()).queryAllByRole("group").map((g) => g.getAttribute("aria-labelledby") && document.getElementById(g.getAttribute("aria-labelledby")!)?.textContent);

async function type(text: string) {
  fireEvent.change(field(), { target: { value: text } });
  await settle();
}

function key(k: string, init: KeyboardEventInit = {}) {
  fireEvent.keyDown(field(), { key: k, ...init });
}

beforeEach(() => {
  forgetLastQuery();
  atlasStore.setState(createAtlasStore().getState());
  (globalThis as { __atlasPreviewCalls?: unknown[] }).__atlasPreviewCalls = [];
});
afterEach(() => {
  vi.restoreAllMocks();
});

test("Ctrl+K and Cmd+K open the box and put the focus in it; Escape closes it", async () => {
  await open();
  expect(field().getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("listbox")).toBeNull();
  // The closed box shows its shortcut.
  expect(document.querySelector(".search-shortcut")?.textContent).toMatch(/K/);
  const chord = new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true, cancelable: true });
  act(() => {
    window.dispatchEvent(chord);
  });
  await settle();
  expect(chord.defaultPrevented).toBe(true);
  expect(atlasStore.getState().local.searchOpen).toBe(true);
  expect(document.activeElement).toBe(field());
  expect(field().getAttribute("aria-expanded")).toBe("true");
  key("Escape");
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  expect(screen.queryByRole("listbox")).toBeNull();
  // Cmd+K too; Ctrl+Shift+K is not the shortcut.
  const shifted = new KeyboardEvent("keydown", { key: "K", ctrlKey: true, shiftKey: true, bubbles: true, cancelable: true });
  act(() => {
    window.dispatchEvent(shifted);
  });
  expect(shifted.defaultPrevented).toBe(false);
  act(() => {
    window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", metaKey: true, bubbles: true, cancelable: true }));
  });
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(true);
});

test.each(["native", "blocks", "docked"])("Escape with no opener returns focus in the %s view", async (view) => {
  await open();
  render(view === "native" ? <div className="input-surface" tabIndex={0} />
    : view === "blocks" ? <div className="bw-canvas"><canvas tabIndex={0} /></div>
    : <SearchButton />);
  const target = view === "docked" ? screen.getByRole("button", { name: "Search" })
    : document.querySelector(view === "native" ? ".input-surface" : ".bw-canvas canvas");
  expect(document.activeElement).toBe(document.body);
  fireEvent.keyDown(window, { key: "k", ctrlKey: true });
  expect(document.activeElement).toBe(field());
  key("Escape");
  expect(field().getAttribute("aria-expanded")).toBe("false");
  expect(document.activeElement).toBe(target);
});

test("the empty box lists the landmarks and one line of examples, then recent searches", async () => {
  const { storage } = await open();
  // Measures are current: the top-ranked files are the landmarks.
  act(() => {
    const m = atlasStore.getState().mirror!;
    atlasStore.setState({ mirror: { ...m, links: { ...m.links, phase: "ready", measuresCurrent: true } } });
  });
  fireEvent.focus(field());
  await settle();
  expect(groupNames()).toEqual(["Landmarks"]);
  expect(screen.getByText(/Try a file or symbol name/)).toBeTruthy();
  expect(screen.getByText(/most of the code depends on/)).toBeTruthy();
  expect(options().map((o) => o.textContent)).toEqual([
    "Filemain.rssrc/main.rs",
    "Filelib.rssrc/lib.rs",
    "File<b>not bold</b>.rssrc/<b>not bold</b>.rs",
  ]);
  // A search that flies somewhere is remembered for this repository.
  await type("lib");
  key("Enter");
  await settle();
  fireEvent.focus(field());
  await type("");
  expect(groupNames()).toEqual(["Recent searches", "Landmarks"]);
  expect(options()[0].textContent).toContain("lib");
  // While the measures wait to be redone, the same list is just "Files".
  act(() => {
    const m = atlasStore.getState().mirror!;
    atlasStore.setState({ mirror: { ...m, links: { ...m.links, measuresCurrent: false } } });
  });
  expect(groupNames()).toEqual(["Recent searches", "Files"]);
  expect(screen.queryByText(/most of the code depends on/)).toBeNull();
  // The example line is help: it fades once a search was made.
  expect(screen.queryByText(/Try a file or symbol name/)).toBeNull();
  expect([...storage.data.values()]).toEqual(['["lib"]']);
  // Choosing a recent search puts it back in the box.
  fireEvent.click(options()[0]);
  await settle();
  expect((field() as HTMLInputElement).value).toBe("lib");
  // The clear control forgets them.
  await type("");
  fireEvent.click(screen.getByRole("button", { name: "Clear recent searches" }));
  await settle();
  expect(groupNames()).toEqual(["Files"]);
  expect([...storage.data.values()]).toEqual(["[]"]);
  expect(document.activeElement).toBe(field());
});

test("typing lists files, symbols and commands in groups, with the match marked", async () => {
  await open();
  fireEvent.focus(field());
  await type("main");
  expect(groupNames()).toEqual(["Files", "Symbols"]);
  const file = options()[0];
  expect(file.querySelector("mark")?.textContent).toBe("main");
  expect(screen.getByText("2 results")).toBeTruthy();
  await type("2d");
  expect(groupNames()).toEqual(["Commands"]);
  expect(options().map((o) => o.textContent)).toEqual(["Switch to 2D"]);
  await type("zzzzqqq");
  expect(options()).toHaveLength(0);
  expect(screen.getByText("Nothing matches.")).toBeTruthy();
});

test("names that look like HTML are shown as text", async () => {
  await open();
  fireEvent.focus(field());
  await type("not bold");
  const row = options()[0];
  expect(row.textContent).toContain("<b>not bold</b>.rs");
  expect(row.querySelector("b")).toBeNull();
});

test("the arrow keys move through the rows and preview each node; Enter selects and flies", async () => {
  const { api } = await open();
  const fly = vi.spyOn(api, "flyTo");
  const select = vi.spyOn(api, "select");
  fireEvent.focus(field());
  await type("ma");
  // Typing alone previews nothing.
  expect(previews()).toEqual([]);
  key("ArrowDown");
  await settle();
  const rows = options();
  expect(rows[0].getAttribute("aria-selected")).toBe("true");
  expect(field().getAttribute("aria-activedescendant")).toBe(rows[0].id);
  key("ArrowDown");
  await settle();
  expect(options()[1].getAttribute("aria-selected")).toBe("true");
  // Down from the last row wraps to the first.
  key("ArrowDown");
  await settle();
  expect(options()[0].getAttribute("aria-selected")).toBe("true");
  // Row two is the symbol main, which the mock numbers after its file.
  expect(previews().map((c) => c.node)).toEqual([id(1), options()[1].id && previews()[1].node, id(1)]);
  expect(previews()[1].node).not.toBe(id(1));
  expect(atlasStore.getState().mirror?.hover?.id).toBe(id(1));
  // The preview never touches the selection.
  expect(select).not.toHaveBeenCalled();
  key("Enter");
  await settle();
  expect(select).toHaveBeenCalledWith(id(1));
  expect(fly).toHaveBeenCalledWith({ node: id(1) });
  // Enter ends the preview where it is (no restore), before it selects.
  expect(previews().at(-1)).toEqual({ node: null, restore: false });
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  expect(atlasStore.getState().mirror?.selection?.id).toBe(id(1));
});

test("Enter refocuses an already selected hit, Escape only restores the preview", async () => {
  const refocus = vi.fn();
  const { api } = await open("small", memory(), refocus);
  const fly = vi.spyOn(api, "flyTo");
  for (const action of ["select", "escape", "reselect"]) {
    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    await type("lib");
    if (action === "escape") {
      key("ArrowDown");
      await settle();
      key("Escape");
    } else {
      key("Enter");
    }
    await settle();
    expect(refocus).toHaveBeenCalledTimes(action === "reselect" ? 1 : 0);
  }
  expect(previews().at(-1)).toEqual({ node: null, restore: true });
  expect(fly).toHaveBeenCalledTimes(2);
});

test("a symbol row flies to the symbol", async () => {
  const { api } = await open();
  const fly = vi.spyOn(api, "flyTo");
  fireEvent.focus(field());
  await type("Config::load");
  const row = options()[0];
  expect(row.textContent).toContain("Config::load");
  fireEvent.click(row);
  await settle();
  expect(fly).toHaveBeenCalledTimes(1);
  expect(atlasStore.getState().mirror?.selection?.kind).toBe("symbol");
});

test("Enter on a command runs it and closes the box", async () => {
  const { api } = await open();
  const mode = vi.spyOn(api, "setMode");
  fireEvent.focus(field());
  await type("2d");
  key("Enter");
  await settle();
  expect(mode).toHaveBeenCalledWith("2d");
  expect(atlasStore.getState().local.searchOpen).toBe(false);
});

test("an older answer that arrives late never replaces the newer list", async () => {
  const { api } = await open();
  const real = api.searchNames.bind(api);
  let releaseSlow: (() => void) | undefined;
  vi.spyOn(api, "searchNames").mockImplementation(async (query, limit) => {
    const answer = await real(query, limit);
    if (query === "m") {
      // The answer to "m" waits until after "lib" has answered.
      await new Promise<void>((r) => (releaseSlow = r));
    }
    return answer;
  });
  fireEvent.focus(field());
  fireEvent.change(field(), { target: { value: "m" } });
  await type("lib");
  expect(options()[0].textContent).toContain("lib.rs");
  await act(async () => {
    releaseSlow?.();
    await new Promise((r) => setTimeout(r, 20));
  });
  expect(options()[0].textContent).toContain("lib.rs");
  expect(options().some((o) => o.textContent?.includes("main.rs"))).toBe(false);
});

test("a cancelled answer is dropped", async () => {
  const { api } = await open();
  fireEvent.focus(field());
  await type("lib");
  const cancelled: NameAnswer = { query: "main", hits: [], cancelled: true, truncated: false, total: 0, totalCapped: false, ms: 0 };
  vi.spyOn(api, "searchNames").mockResolvedValue(cancelled);
  await type("main");
  // The list of "lib" stays until an answer that counts arrives.
  expect(options()[0].textContent).toContain("lib.rs");
});

test("eight rows a group, then Show all opens the rest", async () => {
  const { api } = await open();
  const hits: NameHit[] = Array.from({ length: 12 }, (_, i) => ({
    id: id(i + 1),
    kind: "file",
    text: `file${i}.rs`,
    field: "name",
    tier: "other",
    matched: [0],
    path: `src/file${i}.rs`,
    rank: 1,
  }));
  vi.spyOn(api, "searchNames").mockResolvedValue({ query: "file", hits, cancelled: false, truncated: true, total: 40, totalCapped: false, ms: 1 });
  // Names only: the topic rows of a plain word (#485) arrive on their own timing.
  vi.spyOn(api, "searchTopic").mockResolvedValue({ query: "file", topic: null, hits: [], counts: { strong: 0, likely: 0, mentioned: 0 }, cancelled: false, truncated: false, total: 0, totalCapped: false, notes: [], ms: 1 });
  fireEvent.focus(field());
  await type("file");
  await waitFor(() => expect(options()).toHaveLength(9));
  expect(options()[8].textContent).toBe("Show all: 4 more");
  expect(screen.getByText(/More matches than shown/)).toBeTruthy();
  // Enter on Show all keeps the box open and lists every row sent.
  for (let i = 0; i < 9; i++) key("ArrowDown");
  await settle();
  key("Enter");
  await waitFor(() => expect(options()).toHaveLength(12));
  expect(atlasStore.getState().local.searchOpen).toBe(true);
});

test("route:, table:, env: and @ say they arrive with a later milestone; text: does not ask for names (#485 shows its results)", async () => {
  const { api } = await open();
  const names = vi.spyOn(api, "searchNames");
  fireEvent.focus(field());
  await settle();
  names.mockClear();
  for (const q of ["route:/users", "table:orders", "env:HOME", "@someone"]) {
    await type(q);
    expect(screen.getByText(/arrives with a later milestone/)).toBeTruthy();
    expect(options()).toHaveLength(0);
  }
  await type("text: open file");
  expect(names).not.toHaveBeenCalled();
});

test("with no repository the box says so", async () => {
  await open("empty");
  fireEvent.focus(field());
  await type("main");
  expect(screen.getByText("Open a repository to search it.")).toBeTruthy();
});

test("the docked rail's Search button opens and closes the box", async () => {
  await open();
  render(<SearchButton />);
  const button = screen.getByRole("button", { name: "Search" });
  expect(button.getAttribute("aria-expanded")).toBe("false");
  fireEvent.click(button);
  expect(atlasStore.getState().local.searchOpen).toBe(true);
  fireEvent.click(button);
  expect(atlasStore.getState().local.searchOpen).toBe(false);
});

test("focus leaving the box closes it and ends the preview", async () => {
  await open();
  fireEvent.focus(field());
  await type("ma");
  key("ArrowDown");
  await settle();
  fireEvent.blur(field(), { relatedTarget: document.body });
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  await waitFor(() => expect(atlasStore.getState().mirror?.hover ?? null).toBeNull());
});

test("moves within one frame send one preview, the newest", async () => {
  await open();
  fireEvent.focus(field());
  await type("ma");
  key("ArrowDown");
  key("ArrowDown");
  key("ArrowDown");
  key("ArrowDown");
  // Four moves before the frame (rows 1, 2, 1, 2): one preview, of the row
  // they ended on, the symbol main. Wait for the frame, then for a quiet
  // period, so a second preview would show up.
  await waitFor(() => expect(previews()).toHaveLength(1));
  await settle(60);
  expect(previews()).toHaveLength(1);
  await waitFor(() => expect(atlasStore.getState().mirror?.hover?.kind).toBe("symbol"));
  expect(previews()[0].node).not.toBe(id(1));
  expect(atlasStore.getState().mirror?.hover?.kind).toBe("symbol");
});

test("Escape ends the preview and asks for the camera back; a new query ends it too", async () => {
  await open();
  fireEvent.focus(field());
  await type("ma");
  key("ArrowDown");
  await settle();
  await type("lib");
  // main.rs left the list: its preview ended, without moving the camera back.
  expect(previews().at(-1)).toEqual({ node: null, restore: false });
  expect(atlasStore.getState().mirror?.hover ?? null).toBeNull();
  key("ArrowDown");
  await settle();
  key("Escape");
  await settle();
  expect(previews().at(-1)).toEqual({ node: null, restore: true });
  // Ended once: the blur that follows Escape sends nothing more.
  expect(previews().filter((c) => c.node == null)).toHaveLength(2);
});

test("closing from the docked rail's button ends the preview", async () => {
  await open();
  render(<SearchButton />);
  fireEvent.focus(field());
  await type("ma");
  key("ArrowDown");
  await settle();
  fireEvent.click(screen.getByRole("button", { name: "Search" }));
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  expect(previews().at(-1)).toEqual({ node: null, restore: false });
  expect(atlasStore.getState().mirror?.hover ?? null).toBeNull();
});

// #492: the focus goes back to what had it, on Escape, after Enter on a file and after a command.
test("Escape, Enter and a command give the focus back to where it was", async () => {
  await open();
  const opener = document.createElement("button");
  document.body.append(opener);
  const reopen = async () => {
    opener.focus();
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "k", ctrlKey: true, bubbles: true, cancelable: true }));
    });
    await settle();
    expect(document.activeElement).toBe(field());
  };
  await reopen();
  key("Escape");
  await settle();
  expect(document.activeElement).toBe(opener);
  await reopen();
  await type("fit");
  key("Enter");
  await settle();
  expect(document.activeElement).toBe(opener);
  await reopen();
  await type("ma");
  key("Enter");
  await settle();
  expect(atlasStore.getState().local.searchOpen).toBe(false);
  expect(document.activeElement).toBe(opener);
  opener.remove();
});

test("a typed path loads a custom lens file; a bad file keeps the box open with its message (#561)", async () => {
  await open();
  fireEvent.focus(field());
  await type("/data/bad-lens.csv");
  const row = screen.getByRole("option", { name: /Load custom lens file: \/data\/bad-lens\.csv/ });
  fireEvent.click(row);
  await settle();
  expect(screen.getByRole("alert").textContent).toMatch(/line 3: the value "x" is not a number/);
  expect(atlasStore.getState().local.searchOpen).toBe(true);
  expect(atlasStore.getState().mirror?.lens).not.toBe("custom");
  // Typing again clears the message; a good file shows the lens and closes.
  await type("/data/lens.csv");
  expect(screen.queryByRole("alert")).toBeNull();
  fireEvent.click(screen.getByRole("option", { name: /Load custom lens file: \/data\/lens\.csv/ }));
  await settle();
  expect(atlasStore.getState().mirror?.lens).toBe("custom");
  expect(atlasStore.getState().local.searchOpen).toBe(false);
});

test("the custom lens command without a path says what to type (#561)", async () => {
  await open();
  fireEvent.focus(field());
  await type("custom lens");
  fireEvent.click(screen.getByRole("option", { name: /Load a custom lens/ }));
  await settle();
  expect(screen.getByRole("alert").textContent).toMatch(/full path/);
  expect(atlasStore.getState().local.searchOpen).toBe(true);
});
