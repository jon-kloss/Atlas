import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { LinkRow, LinksFrame } from "../api/frame";
import { atlasStore, createAtlasStore } from "../state/store";
import { ConnectionsTab } from "./ConnectionsTab";
import { api } from "../api/client";

const held = vi.hoisted(() => ({
  connections: undefined as unknown as (id: string) => Promise<unknown>,
  sites: undefined as unknown as (a: string, b: string, k: string) => Promise<unknown>,
}));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: {
    ...(await import("../api/mock/export")).createMockExport(),
    getConnections: (id: string) => held.connections(id),
    getEdgeSites: (a: string, b: string, k: string) => held.sites(a, b, k),
  },
}));

const id = (n: number) => n.toString(16).padStart(16, "0");
const row = (n: number, over: Partial<LinkRow> = {}): LinkRow => ({
  id: id(n), kind: "file", direction: "out", edgeKind: "imports", confidence: "resolved",
  depth: 0, level: null, count: 1, group: 0, line: 0, name: `f${n}.rs`, path: `src/f${n}.rs`, ...over,
});
const frame = (rows: LinkRow[]): LinksFrame =>
  ({ meta: { total: rows.length, grain: "file", includePossible: true, summary: { query: "connections" } }, rows }) as unknown as LinksFrame;
const sel = { id: id(0), kind: "file", name: "a.rs", path: "src/a.rs" } as const;

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
  held.sites = async () => frame([]);
});
afterEach(cleanup);

function ready() {
  const s = atlasStore.getState();
  const links = { phase: "ready", measuresCurrent: true, generation: 1, nodes: [], more: false };
  atlasStore.setState({ mirror: { ...(s.mirror ?? ({} as never)), links } as never });
}

test("five thousand rows draw only the rows in view, and Possible stays off", async () => {
  ready();
  const rows = Array.from({ length: 5000 }, (_, i) => row(i + 1, { count: 5000 - i, confidence: i % 10 === 0 ? "possible" : "resolved" }));
  held.connections = async () => frame(rows);
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  await screen.findAllByTestId("connections-row");
  expect(screen.getAllByTestId("connections-row").length).toBeLessThan(40);
  expect(screen.getByTestId("connections-hidden").textContent).toBe("500 possible hidden");
  expect(screen.getAllByTestId("connections-group")[0].textContent).toContain("4,500 files");
  const list = screen.getByTestId("connections-list");
  Object.defineProperty(list, "scrollTop", { value: 30 * 3000, configurable: true });
  fireEvent.scroll(list);
  await waitFor(() => expect(screen.getAllByTestId("connections-row")[0].textContent).not.toContain("f1.rs"));
  fireEvent.click(screen.getByTestId("connections-possible"));
  await waitFor(() => expect(screen.queryByTestId("connections-hidden")).toBeNull());
});

test("export each connection group with the current Possible filter and deduplicated co-changes", async () => {
  ready();
  held.connections = async () => frame([
    row(1), row(2, { direction: "in", edgeKind: "calls" }), row(3, { confidence: "possible" }),
    row(4, { edgeKind: "changesWith" }), row(4, { edgeKind: "changesWith", direction: "in" }),
  ]);
  render(<ConnectionsTab selection={{ ...sel, kind: "symbol", name: "parse" }} onOpenCode={() => {}} />);
  const save = vi.spyOn(api, "exportList");
  const group = await screen.findByRole("combobox", { name: "List to export" });
  for (const value of ["all", "in/calls", "together", "out/imports"]) {
    fireEvent.change(group, { target: { value } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Export JSON" })); });
  }
  expect(save.mock.calls[0][0].rows).toHaveLength(3);
  expect(save.mock.calls[1][0].rows).toEqual([["symbol", "parse", "src/a.rs", "in", "calls", "f2.rs", "src/f2.rs", "resolved", 1]]);
  expect(save.mock.calls[2][0].rows).toEqual([["symbol", "parse", "src/a.rs", "", "changesWith", "f4.rs", "src/f4.rs", "resolved", 1]]);
  expect(save.mock.calls[3][0].rows).toHaveLength(1);
  fireEvent.click(screen.getByTestId("connections-possible"));
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Export CSV" })); });
  expect(save.mock.calls[4][0].rows).toHaveLength(4);
  save.mockRestore();
});

test("a row opens the code at its first site; an incoming row looks in the other file", async () => {
  ready();
  held.connections = async () => frame([row(1), row(2, { direction: "in", edgeKind: "calls" })]);
  const calls: string[][] = [];
  held.sites = async (a, b, k) => {
    calls.push([a, b, k]);
    return frame([row(a === sel.id ? 0 : 2, { line: 42 })]);
  };
  const open = vi.fn();
  render(<ConnectionsTab selection={sel} onOpenCode={open} />);
  const rows = await screen.findAllByTestId("connections-row");
  await act(async () => fireEvent.click(rows[1]));
  await waitFor(() => expect(open).toHaveBeenCalledTimes(1));
  expect(calls[0]).toEqual([id(2), sel.id, "calls"]);
  expect(open.mock.calls[0][0]).toMatchObject({ id: id(2), line: 42, path: "src/f2.rs" });
});

test("a connection with no site opens the other file; none at all says so", async () => {
  ready();
  held.connections = async () => frame([row(1, { edgeKind: "changesWith" })]);
  const open = vi.fn();
  render(<ConnectionsTab selection={sel} onOpenCode={open} />);
  const one = await screen.findByTestId("connections-row");
  await act(async () => fireEvent.click(one));
  await waitFor(() => expect(open).toHaveBeenCalled());
  expect(open.mock.calls[0][0]).toMatchObject({ id: id(1), path: "src/f1.rs" });
  expect(open.mock.calls[0][0].line).toBeUndefined();
});

test("repository text is text, not HTML", async () => {
  ready();
  held.connections = async () => frame([row(1, { path: "<img src=x onerror=alert(1)>.rs" })]);
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  await screen.findByTestId("connections-row");
  expect(document.querySelector("img")).toBeNull();
});

test("before the connections are found it says so and asks for nothing", async () => {
  const ask = vi.fn(async () => frame([]));
  held.connections = ask;
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  expect(await screen.findByText("Connections are not found yet.")).toBeTruthy();
  expect(ask).not.toHaveBeenCalled();
});

test("an empty answer and a failed answer", async () => {
  ready();
  held.connections = async () => frame([]);
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  expect(await screen.findByText("No connections found.")).toBeTruthy();
  cleanup();
  held.connections = async () => {
    throw new Error("no");
  };
  vi.spyOn(console, "error").mockImplementation(() => {});
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  expect(await screen.findByText("Could not load the connections.")).toBeTruthy();
});

test("Esc in the list puts focus on the tab, not the page body (#506)", async () => {
  ready();
  held.connections = async () => frame([row(1)]);
  render(
    <div role="tabpanel" aria-labelledby="t1">
      <button id="t1" role="tab">Connections</button>
      <ConnectionsTab selection={sel} onOpenCode={() => {}} />
    </div>,
  );
  const r = await screen.findByTestId("connections-row");
  r.focus();
  fireEvent.keyDown(r, { key: "Escape" });
  expect(document.activeElement).toBe(screen.getByRole("tab"));
});

test("long paths keep the file name and carry the full path as a title (#506)", async () => {
  ready();
  const dir = "packages/very-long-directory-name/another-long-directory/";
  held.connections = async () => frame(["alpha.rs", "bravo.rs", "charlie.rs"].map((n, i) => row(i + 1, { path: dir + n, name: n })));
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  const rows = await screen.findAllByTestId("connections-row");
  const bases = rows.map((r) => r.querySelector(".connections-base")?.textContent);
  expect(bases).toEqual(["charlie.rs", "alpha.rs", "bravo.rs"].sort((a, b) => bases.indexOf(a) - bases.indexOf(b)));
  expect(new Set(bases).size).toBe(3);
  for (const r of rows) expect(r.querySelector(".connections-path")?.getAttribute("title")).toContain(dir);
});

test("rows of the old selection are dimmed while the new answer is on its way (#506)", async () => {
  ready();
  held.connections = async (i) => (i === sel.id ? frame([row(1)]) : new Promise(() => {}));
  const { rerender } = render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  await screen.findByTestId("connections-row");
  rerender(<ConnectionsTab selection={{ ...sel, id: id(9) }} onOpenCode={() => {}} />);
  expect(screen.getByTestId("connections-list").className).toContain("is-stale");
});

test("Changes together with is shown once (#533)", async () => {
  ready();
  held.connections = async () => frame([row(1, { edgeKind: "changesWith" })]);
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  await screen.findByTestId("connections-row");
  expect(screen.getAllByText("Changes together with")).toHaveLength(1);
  const head = screen.getByTestId("connections-together").textContent ?? "";
  expect(head).toContain("1 file, changed together 1 time");
  expect(head).not.toContain("reference");
});

test("with no links the Possible checkbox is not shown (#533)", async () => {
  held.connections = async () => frame([]);
  render(<ConnectionsTab selection={sel} onOpenCode={() => {}} />);
  expect(await screen.findByText("Connections are not found yet.")).toBeTruthy();
  expect(screen.queryByTestId("connections-possible")).toBeNull();
});
