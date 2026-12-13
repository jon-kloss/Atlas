import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import type { Overview } from "../api/bindings";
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

test("nothing selected shows nothing", async () => {
  await open();
  expect(screen.queryByTestId("inspector-content")).toBeNull();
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
  expect(document.body.textContent).not.toMatch(/imports|used by|callers|risk|summary/i);
  expect(screen.getAllByRole("tab").map((t) => t.textContent)).toEqual(["Overview", "Code"]);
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

test("a module has no overview yet: the header and a note", async () => {
  const api = await open("small");
  await act(async () => {
    await api.flyTo({ node: "0000000000000020" });
  });
  // Selecting a module is not possible in the mock; a failing overview is the same path.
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
