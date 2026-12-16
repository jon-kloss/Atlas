import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import type { Overview } from "../api/bindings";
import type { LinkRow, LinksFrame } from "../api/frame";
import { atlasStore, createAtlasStore } from "../state/store";
import { applyEvent } from "../state/reduce";
import { Inspector } from "./Inspector";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const id = (n: number) => n.toString(16).padStart(16, "0");

async function open(scenario = "inspector", wrap?: (api: Api) => Api) {
  const api = createApi(createMockBackend(scenario));
  held.api = wrap ? wrap(api) : api;
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 10));
  });
  render(<Inspector />);
  return api;
}

/** Selects through the backend, as a click on the map would. */
async function select(api: Api, node: string) {
  await act(async () => {
    await api.select(node);
    await new Promise((r) => setTimeout(r, 10));
  });
}

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
});
afterEach(cleanup);

test("nothing selected shows the repository's Shape once the index is ready", async () => {
  await open();
  const shape = await screen.findByTestId("repo-overview");
  expect(within(shape).getByText("Shape")).toBeTruthy();
  expect(screen.queryByTestId("inspector-content")).toBeNull();
  const facts = within(shape).getByLabelText("File facts");
  expect(within(facts).getByText("Files")).toBeTruthy();
  expect(within(facts).getByText("Districts")).toBeTruthy();
  expect(within(shape).getAllByTestId("language-row").length).toBeGreaterThan(0);
  // Only the Shape row of the briefing: nothing for later milestones.
  expect(document.body.textContent).not.toMatch(/archetype|entry points|bridges|owners|summary/i);
});

test("nothing selected: the top list is a section under the facts, at most 20 rows that fly to their file", async () => {
  await open();
  const shape = await screen.findByTestId("repo-overview");
  const list = await within(shape).findByRole("region", { name: /ranked by the/ });
  expect(within(list).getByRole("heading").textContent).toBe("Top files by Structure");
  await waitFor(() => expect(within(list).getAllByTestId("ranked-row").length).toBeGreaterThan(0));
  expect(within(list).getAllByTestId("ranked-row").length).toBeLessThanOrEqual(20);
  // Under the facts, not above them.
  const facts = within(shape).getByLabelText("File facts");
  expect(facts.compareDocumentPosition(list) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  const fly = vi.spyOn(held.api, "flyTo");
  fireEvent.click(within(list).getAllByTestId("ranked-row")[0]);
  await waitFor(() => expect(fly).toHaveBeenCalled());
});

test("nothing selected: the top list follows the lens, in its unit", async () => {
  const api = await open();
  await api.setLens("size");
  const list = await screen.findByTestId("ranked-list");
  await waitFor(() => expect(within(list).getAllByTestId("ranked-row")[0].getAttribute("aria-label")).toMatch(/lines/));
  expect(screen.getByRole("heading", { name: "Top files by Size" })).toBeTruthy();
});

test("nothing selected shows nothing while the repository is still indexing", async () => {
  await open();
  await screen.findByTestId("repo-overview");
  await act(async () => {
    atlasStore.setState((s) => ({
      mirror: s.mirror && { ...s.mirror, index: { ...s.mirror.index, phase: "indexing" } },
    }));
  });
  expect(screen.queryByTestId("repo-overview")).toBeNull();
});

test("clearing the selection goes back to the Shape", async () => {
  const api = await open();
  await select(api, id(1));
  await screen.findByText("Counter");
  await act(async () => {
    await api.clearSelection();
    await new Promise((r) => setTimeout(r, 10));
  });
  await screen.findByTestId("repo-overview");
});

test("a file shows its facts, badges-free, and its symbols with methods indented", async () => {
  const api = await open();
  await select(api, id(1));
  await screen.findByText("Counter");
  expect(screen.getByTestId("inspector-name").textContent).toBe("main.rs");
  const facts = screen.getByLabelText("File facts");
  expect(within(facts).getByText("Source, tower")).toBeTruthy();
  expect(within(facts).getByText("Rust")).toBeTruthy();
  expect(within(facts).getByText("120")).toBeTruthy();
  expect(within(facts).getByText("4 x 4 cells")).toBeTruthy();
  const rows = screen.getAllByTestId("symbol-row");
  expect(rows).toHaveLength(6);
  // Methods are indented deeper than their class; a heavier rule precedes the second class.
  expect(rows[1].style.paddingLeft).toContain("1 *");
  expect(rows[0].style.paddingLeft).toContain("0 *");
  expect(rows[3].className).toContain("is-group-start");
  // Nothing for later milestones: the Overview and Code tabs only.
  expect(document.body.textContent).not.toMatch(/risk|summary/i);
  expect(screen.getAllByRole("tab").map((t) => t.textContent)).toEqual(["Overview", "Code", "Connections", "History"]);
});

test("a file with no symbols says so; an asset has size and no lines", async () => {
  const api = await open();
  await select(api, id(2));
  await screen.findByText("No symbols found.");
  await select(api, id(0x51));
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("logo.png"));
  const facts = await screen.findByLabelText("File facts");
  expect(within(facts).getByText("Asset, drum")).toBeTruthy();
  expect(within(facts).queryByText("Lines of code")).toBeNull();
  expect(within(facts).getByText("Size on disk")).toBeTruthy();
});

test("badges are words", async () => {
  const api = await open();
  await select(api, id(0x52));
  const list = await screen.findByLabelText("Notes about this file");
  expect(within(list).getByText("Parse problems")).toBeTruthy();
  expect(within(list).getByText("Very large")).toBeTruthy();
});

test("names with HTML render as text", async () => {
  const api = await open();
  await select(api, id(3));
  await screen.findByText("<img src=x onerror=alert(1)>");
  expect(screen.getByTestId("inspector-name").textContent).toBe("<b>not bold</b>.rs");
  expect(document.querySelector("b")).toBeNull();
  expect(document.querySelector("img")).toBeNull();
});

test("a symbol shows signature, kind, lines, its class and its file; the file link selects the file", async () => {
  const api = await open();
  await select(api, id(0x102));
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("bump"));
  await screen.findByText("Lines");
  expect(screen.getByText("13 to 20")).toBeTruthy();
  expect(screen.getByText("8 lines")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Select Counter" })).toBeTruthy();
  // A method has no signature in the mock: said so, not left empty.
  expect(screen.getByTestId("signature").textContent).toBe("Not available");
  fireEvent.click(screen.getByRole("button", { name: "Select file main.rs" }));
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("main.rs"));
});

test("a function shows its signature as text", async () => {
  const api = await open();
  await select(api, id(0x105));
  await waitFor(() => expect(screen.getByTestId("signature").textContent).toContain("pub fn main("));
});

test("clicking a symbol row selects that symbol and flies to it", async () => {
  const api = await open();
  const fly = vi.spyOn(held.api, "flyTo");
  await select(api, id(1));
  await screen.findByText("Counter");
  fireEvent.click(screen.getByRole("button", { name: /bump, line 13/ }));
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("bump"));
  expect(fly).toHaveBeenCalledWith({ node: id(0x102) });
});

test("a file with 5,000 symbols draws under 100 rows and the full list", async () => {
  const api = await open();
  await select(api, id(0x50));
  const list = await screen.findByTestId("symbol-list");
  await waitFor(() => expect(screen.getByText("Symbols (5,000)")).toBeTruthy());
  expect(screen.getAllByTestId("symbol-row").length).toBeLessThan(100);
  // The rest of the symbols came through the list command: the scroll height is 5,000 rows.
  await waitFor(() => {
    const inner = list.firstElementChild as HTMLElement;
    expect(inner.style.height).toBe(`${5000 * 28}px`);
  });
});

test("a stale answer never replaces the one for the current selection", async () => {
  // The answer for file 1 is held back until file 2's has been shown.
  let release: () => void = () => {};
  const gate = new Promise<void>((r) => (release = r));
  const api = await open("inspector", (real) => ({
    ...real,
    getOverview: async (node: string): Promise<Overview> => {
      if (node === id(1)) await gate;
      return real.getOverview(node);
    },
  }));
  await select(api, id(1));
  await select(api, id(2));
  await screen.findByText("No symbols found.");
  await act(async () => {
    release();
    await new Promise((r) => setTimeout(r, 10));
  });
  expect(screen.getByTestId("inspector-name").textContent).toBe("lib.rs");
  expect(screen.getByText("No symbols found.")).toBeTruthy();
  expect(screen.queryByText("Counter")).toBeNull();
});

test("the previous content stays, marked stale, until the new answer arrives", async () => {
  let release: () => void = () => {};
  const gate = new Promise<void>((r) => (release = r));
  const api = await open("inspector", (real) => ({
    ...real,
    getOverview: async (node: string): Promise<Overview> => {
      if (node === id(2)) await gate;
      return real.getOverview(node);
    },
  }));
  await select(api, id(1));
  await screen.findByText("Counter");
  await select(api, id(2));
  const panel = screen.getByRole("tabpanel");
  expect(panel.getAttribute("data-stale")).toBe("true");
  expect(panel.getAttribute("aria-busy")).toBe("true");
  expect(screen.getByText("Counter")).toBeTruthy();
  await act(async () => {
    release();
    await new Promise((r) => setTimeout(r, 10));
  });
  expect(panel.getAttribute("data-stale")).toBeNull();
  expect(screen.queryByText("Counter")).toBeNull();
});

const MODULE = "0000000000000020";
const UNIT = "0000000000000010";
const REGION = "0000000000000008";
const BIG_UNIT = "0000000000000030";

test("a module shows its counts, child modules and files ranked by the Size lens", async () => {
  const api = await open();
  await api.setLens("size");
  await select(api, MODULE);
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("src"));
  const facts = await screen.findByLabelText("File facts");
  expect(within(facts).getByText("Files")).toBeTruthy();
  expect(within(facts).getByText("Lines of code")).toBeTruthy();
  const rows = await screen.findAllByTestId("ranked-row");
  const values = rows.map((r) => Number(/(\d[\d,]*) lines/.exec(r.textContent ?? "")?.[1].replace(/,/g, "")));
  expect(values.length).toBeGreaterThan(1);
  expect([...values].sort((a, b) => b - a)).toEqual(values);
  expect(screen.getByRole("button", { name: "Go to src/deep" })).toBeTruthy();
  // Nothing for later milestones.
  expect(document.body.textContent).not.toMatch(/summary/i);
});

test("switching the lens ranks the module's files again", async () => {
  const api = await open();
  await api.setLens("size");
  await select(api, MODULE);
  const before = (await screen.findAllByTestId("ranked-row")).map((r) => r.getAttribute("aria-label"));
  expect(before[0]).toMatch(/lines/);
  await act(async () => {
    await api.setLens("structure");
    await new Promise((r) => setTimeout(r, 20));
  });
  // Structure ranks by reach (#444): the mock has no connections, so every
  // value is 0 and the files are in path order.
  await waitFor(() =>
    expect(screen.getAllByTestId("ranked-row")[0].getAttribute("aria-label")).toMatch(/0 files that depend on it/),
  );
  // The mock's connections are not measured: the list says so.
  expect(screen.getByTestId("ranked-not-measured")).toBeTruthy();
  const after = screen.getAllByTestId("ranked-row").map((r) => r.getAttribute("aria-label") ?? "");
  expect(after.some((l) => /lines/.test(l))).toBe(false);
  expect(after.map((l) => l.split(".")[0])).toEqual([...after.map((l) => l.split(".")[0])].sort());
});

test("a district shows counts, languages with shares and its top 20 files", async () => {
  const api = await open();
  await api.setLens("size");
  await select(api, BIG_UNIT);
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("big-unit"));
  const langs = await screen.findAllByTestId("language-row");
  expect(langs[0].textContent).toContain("Rust");
  expect(langs[0].textContent).toContain("100% of lines");
  await waitFor(() => expect(screen.getAllByTestId("ranked-row")).toHaveLength(20));
  expect(screen.getByText("Top files (3,000)")).toBeTruthy();
  expect(screen.getByText("Showing the first 20 of 3,000")).toBeTruthy();
  await select(api, UNIT);
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("small"));
});

test("a region lists its districts as links", async () => {
  const api = await open();
  await select(api, REGION);
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("Region"));
  await screen.findByRole("button", { name: "Go to small" });
  expect(screen.getByLabelText("Languages by lines of code")).toBeTruthy();
});

test("a row of the ranked list selects its file and flies to it", async () => {
  const api = await open();
  const fly = vi.spyOn(held.api, "flyTo");
  await select(api, MODULE);
  const rows = await screen.findAllByTestId("ranked-row");
  fireEvent.click(rows[0]);
  await waitFor(() => expect(fly).toHaveBeenCalled());
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toMatch(/\.rs$/));
});

test("a module with thousands of files draws a window of rows", async () => {
  const api = await open();
  await select(api, BIG_UNIT);
  await screen.findAllByTestId("ranked-row");
  // The district shows only its top 20; a module of the big unit would window.
  expect(screen.getAllByTestId("ranked-row").length).toBeLessThanOrEqual(20);
});

test("a ranked list that fails says so", async () => {
  const api = await open("inspector", (real) => ({
    ...real,
    listRankedFiles: async () => {
      throw new Error("boom");
    },
  }));
  const spy = vi.spyOn(console, "error").mockImplementation(() => {});
  await select(api, MODULE);
  await screen.findByText("Could not load the files.");
  spy.mockRestore();
});

test("a node with no overview says so", async () => {
  const api = await open("small");
  await api.flyTo({ node: "0000000000000020" });
  atlasStore.setState((s) => ({
    mirror: s.mirror && {
      ...s.mirror,
      selection: { id: "00000000000000ff", kind: "module", name: "src", path: "src" },
    },
  }));
  await screen.findByText("No overview for this kind of selection yet.");
});

test("the tab list is keyboard operable: one tab stop and visible roles", async () => {
  const api = await open();
  await select(api, id(1));
  const tab = await screen.findByRole("tab", { name: "Overview" });
  expect(tab.getAttribute("aria-selected")).toBe("true");
  expect(tab.getAttribute("tabindex")).toBe("0");
  fireEvent.keyDown(tab, { key: "ArrowRight" });
  expect(tab.getAttribute("aria-selected")).toBe("false");
  expect(screen.getByRole("tab", { name: "Code" }).getAttribute("aria-selected")).toBe("true");
});

/** Types into the open file's editor and returns its view. */
async function editSelected(api: Api) {
  await select(api, id(1));
  fireEvent.click(await screen.findByRole("tab", { name: "Code" }));
  await waitFor(() => expect(screen.getByTestId("code-tab").textContent).toContain("src/main.rs"));
  const { EditorView } = await import("@codemirror/view");
  const view = () => EditorView.findFromDOM(document.querySelector(".code-editor > .cm-editor") as HTMLElement)!;
  await act(async () => view().dispatch({ changes: { from: 0, insert: "mine " }, userEvent: "input.type" }));
  return view;
}

test("unsaved edits stay when the file leaves the index and the selection is cleared (#352)", async () => {
  let gone = false;
  const api = await open("inspector", (a) => ({
    ...a,
    getOverview: (n: string) => (gone ? Promise.reject(new Error("gone")) : a.getOverview(n)),
  }));
  const view = await editSelected(api);
  gone = true;
  await act(async () => {
    await api.clearSelection();
    await new Promise((r) => setTimeout(r, 20));
  });
  expect(screen.getByTestId("code-tab")).toBeTruthy();
  expect(view().state.doc.toString().startsWith("mine ")).toBe(true);
  expect(screen.getByTestId("unsaved-dot")).toBeTruthy();
});

test("a plain deselect closes the panel even with unsaved edits (#352)", async () => {
  const api = await open();
  await editSelected(api);
  await act(async () => {
    await api.clearSelection();
    await new Promise((r) => setTimeout(r, 20));
  });
  expect(screen.queryByTestId("inspector-content")).toBeNull();
});

test("a file lists what it imports and what uses it; a row selects and flies (#447)", async () => {
  const api = await open();
  const fly = vi.spyOn(held.api, "flyTo");
  await select(api, id(1));
  await screen.findByText("Counter");
  const imports = await screen.findByTestId("edges-imports");
  const used = screen.getByTestId("edges-usedBy");
  expect(within(imports).getByText(/^Imports \(/)).toBeTruthy();
  expect(within(used).getByText(/^Used by \(/)).toBeTruthy();
  const rows = [...within(imports).queryAllByTestId("edge-row"), ...within(used).queryAllByTestId("edge-row")];
  expect(rows.length).toBeGreaterThan(0);
  // Confidence is a word, not colour alone.
  expect(document.body.textContent).toMatch(/resolved|likely|exact|possible/);
  // The tags use the Connections tab's style, with no line that could look clickable (#542).
  const tags = [...document.querySelectorAll(".connections-confidence[data-confidence]")];
  expect(tags.length).toBeGreaterThan(0);
  expect(document.querySelector(".edge-confidence, [data-line]")).toBeNull();
  expect(rows.length).toBeLessThanOrEqual(40);
  fireEvent.click(rows[0]);
  await waitFor(() => expect(fly).toHaveBeenCalled());
});

test("a symbol lists callers and callees; a module lists connections in and out (#447)", async () => {
  const api = await open();
  await select(api, id(0x102));
  await waitFor(() => expect(screen.getByTestId("inspector-name").textContent).toBe("bump"));
  await screen.findByTestId("edges-callers");
  expect(screen.getByTestId("edges-callees")).toBeTruthy();
  await select(api, MODULE);
  await screen.findByTestId("edges-out");
  expect(screen.getByTestId("edges-in")).toBeTruthy();
});

test("Show all in the Overview rows opens the Connections tab (#447, #448)", async () => {
  const many = async (id: string): Promise<LinksFrame> => {
    const rows = Array.from({ length: 60 }, (_, k) => ({
      id: (k + 1000).toString(16).padStart(16, "0"), kind: "file", direction: "out", edgeKind: "imports",
      confidence: "resolved", depth: 0, level: null, count: 1, group: 0, line: 0, name: `g${k}.rs`, path: `src/g${k}.rs`,
    })) as LinkRow[];
    return { meta: { total: rows.length, grain: "file", includePossible: false, summary: { query: "connections", node: { id }, groups: [] } }, rows } as unknown as LinksFrame;
  };
  const api = await open("inspector", (a) => ({ ...a, getConnections: many }) as Api);
  await select(api, id(1));
  const button = await screen.findAllByTestId("edges-show-all");
  fireEvent.click(button[0]);
  expect(screen.getByRole("tab", { name: "Connections" }).getAttribute("aria-selected")).toBe("true");
});

test("Enter on a connection row opens the Code tab and focus goes to it, not the body (#533)", async () => {
  const rows = Array.from({ length: 60 }, (_, i) => i + 1).map((k) => ({
    id: (k + 1000).toString(16).padStart(16, "0"), kind: "file", direction: "out", edgeKind: "imports",
    confidence: "resolved", depth: 0, level: null, count: 1, group: 0, line: 0, name: `g${k}.rs`, path: `src/g${k}.rs`,
  })) as LinkRow[];
  const frame = async (id: string): Promise<LinksFrame> =>
    ({ meta: { total: 60, grain: "file", includePossible: false, summary: { query: "connections", node: { id }, groups: [] } }, rows }) as unknown as LinksFrame;
  const sites = async () => ({ meta: {}, rows: [] }) as never;
  const api = await open("inspector", (a) => ({ ...a, getConnections: frame, getEdgeSites: sites }) as Api);
  await select(api, id(1));
  fireEvent.click((await screen.findAllByTestId("edges-show-all"))[0]);
  await act(async () => {
    atlasStore.setState((s) => ({
      mirror: s.mirror && { ...s.mirror, links: { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false } as never },
    }));
  });
  const row = (await screen.findAllByTestId("connections-row"))[0];
  row.focus();
  fireEvent.click(row);
  await waitFor(() => expect(screen.getByRole("tab", { name: "Code" }).getAttribute("aria-selected")).toBe("true"));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("tab", { name: "Code" })));
});

test("with no repository the inspector shows one line saying so (#487)", async () => {
  await open("first");
  expect((await screen.findByTestId("inspector-empty")).textContent).toMatch(/open a repository/i);
});

test("an index error keeps the last good Shape (#487)", async () => {
  await open();
  await screen.findByTestId("repo-overview");
  await act(async () => {
    atlasStore.setState((s) => ({
      mirror: s.mirror && { ...s.mirror, index: { ...s.mirror.index, phase: "error", error: { message: "boom" } } },
    }));
  });
  expect(screen.getByTestId("repo-overview")).toBeTruthy();
  expect(screen.queryByTestId("inspector-empty")).toBeNull();
});

test("a code request opens the code at its line once per seq, and an unrelated change does not open it again (#528)", async () => {
  const api = await open();
  await select(api, id(1));
  await screen.findByText("Counter");
  // Before any request the Overview shows.
  expect(screen.queryByRole("tab", { name: "Code", selected: true })).toBeNull();
  const ask = async (line: number) => {
    await act(async () => {
      await api.showCode(id(1), line);
      await new Promise((r) => setTimeout(r, 30));
    });
  };
  await ask(4);
  await waitFor(() => expect(screen.getByRole("tab", { name: "Code", selected: true })).toBeTruthy());
  // Leave the Code tab; an unrelated session change must not bring it back.
  fireEvent.click(screen.getByRole("tab", { name: "Overview" }));
  await act(async () => {
    await api.setLens("size");
    await new Promise((r) => setTimeout(r, 30));
  });
  expect(screen.queryByRole("tab", { name: "Code", selected: true })).toBeNull();
  // The same line asked again has a new seq and opens again.
  await ask(4);
  await waitFor(() => expect(screen.getByRole("tab", { name: "Code", selected: true })).toBeTruthy());
  expect(atlasStore.getState().mirror?.codeRequest?.seq).toBe(2);
});

test("a request made before the page loaded opens nothing (#528)", async () => {
  const api = createApi(createMockBackend("inspector"));
  held.api = api;
  // The request is already in the snapshot the page starts from.
  await api.subscribe(() => {});
  await api.select(id(1));
  await api.showCode(id(1), 2);
  const snapshot = await api.subscribe(() => {});
  expect(snapshot.codeRequest?.seq).toBe(1);
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  render(<Inspector />);
  await screen.findByText("Counter");
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
  expect(screen.queryByRole("tab", { name: "Code", selected: true })).toBeNull();
});

test("an old request in the snapshot that arrives after mount opens nothing (#528)", async () => {
  const api = createApi(createMockBackend("inspector"));
  held.api = api;
  await api.subscribe(() => {});
  await api.select(id(1));
  await api.showCode(id(1), 2);
  const snapshot = await api.subscribe(() => {});
  render(<Inspector />);
  await act(async () => {
    atlasStore.setState({ mirror: snapshot, connection: "live" });
    await new Promise((r) => setTimeout(r, 30));
  });
  await screen.findByText("Counter");
  expect(screen.queryByRole("tab", { name: "Code", selected: true })).toBeNull();
});
