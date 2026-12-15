import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { HistoryInfo } from "../../api/client";
import { atlasStore, createAtlasStore } from "../../state/store";
import { HistoryTab } from "./HistoryTab";

const held = vi.hoisted(() => ({
  history: undefined as unknown as (id: string) => Promise<unknown>,
  select: vi.fn(async (_id: string) => {}),
}));
vi.mock("../../api/client", async (original) => ({
  ...(await original<typeof import("../../api/client")>()),
  api: { getHistory: (id: string) => held.history(id), select: (id: string) => held.select(id) },
}));

const id = (n: number) => n.toString(16).padStart(16, "0");
const sel = { id: id(1), kind: "file", name: "a.rs", path: "src/a.rs" } as const;
const info = (over: Partial<HistoryInfo> = {}): HistoryInfo => ({
  node: id(1), scope: "file", ofFile: null, commits: 41, files: 1,
  firstCommit: 1_700_000_000, lastChange: 1_710_000_000, authorsTotal: 3, basis: "lines",
  authors: [
    { name: "Author A", commits: 20, lines: 600, share: 0.6 },
    { name: "Author B", commits: 15, lines: 300, share: 0.3 },
    { name: "Author C", commits: 6, lines: 100, share: 0.1 },
  ],
  together: [{ id: id(2), name: "<b>b</b>.rs", path: "src/<b>b</b>.rs", commits: 22, share: 0.54 }],
  togetherTotal: 1, busiest: [], ...over,
});

function history(phase: string, over: Record<string, unknown> = {}) {
  const s = atlasStore.getState();
  const h = { phase, commits: 250, blameDone: 0, blameTotal: 0, complete: true, oldestTime: 1_600_000_000, generation: 1, ...over };
  atlasStore.setState({ mirror: { ...(s.mirror ?? ({} as never)), history: h } as never });
}

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
  held.select.mockClear();
});
afterEach(cleanup);

test("a file shows its totals, authors by lines and the files that change with it, as text", async () => {
  history("ready");
  held.history = async () => info();
  render(<HistoryTab selection={sel} />);
  expect((await screen.findByTestId("history-summary")).textContent).toContain("Changed 41 times since 14 Nov 2023. Mostly Author A, 60% of its lines.");
  expect(screen.getByTestId("history-facts").textContent).toContain("14 Nov 2023");
  expect(screen.getAllByTestId("history-author").map((e) => e.textContent)).toEqual(["Author A", "Author B", "Author C"]);
  // The other file's name is text, not markup.
  const row = screen.getByTestId("history-together-row");
  expect(row.textContent).toContain("src/<b>b</b>.rs");
  expect(row.querySelector("b")).toBeNull();
  expect(row.textContent).toContain("54%");
  fireEvent.click(row);
  expect(held.select).toHaveBeenCalledWith(id(2));
  expect(screen.queryByTestId("history-blaming")).toBeNull();
  expect(screen.queryByTestId("history-shallow")).toBeNull();
});

test("while blame is read authors are counted by commits, and a shallow history says so", async () => {
  history("blaming", { complete: false, oldestTime: 1_700_000_000 });
  held.history = async () => info({ basis: "commits", authors: info().authors.map((a) => ({ ...a, lines: 0 })) });
  render(<HistoryTab selection={sel} />);
  expect(await screen.findByTestId("history-blaming")).toBeTruthy();
  expect(screen.getByTestId("history-shallow").textContent).toContain("History goes back to 14 Nov 2023 only");
  expect(screen.getByTestId("history-authors").textContent).toContain("20 commits");
});

test("a container shows totals and its busiest files; a symbol says it is its file's", async () => {
  history("ready");
  held.history = async () =>
    info({ scope: "container", commits: 120, files: 9, together: [], togetherTotal: 0,
      busiest: [{ id: id(3), name: "c.rs", path: "src/c.rs", commits: 30, share: 0.25 }] });
  render(<HistoryTab selection={{ id: id(9), kind: "module", name: "src", path: "src" }} />);
  expect((await screen.findByTestId("history-summary")).textContent).toContain("120 changes across 9 files");
  expect(screen.getByTestId("history-busiest-row").textContent).toContain("src/c.rs");
  expect(screen.queryByTestId("history-together")).toBeNull();
  cleanup();
  held.history = async () => info({ ofFile: id(1) });
  render(<HistoryTab selection={{ id: id(5), kind: "symbol", name: "f", path: null }} />);
  expect(await screen.findByText("History of the file this symbol is in.")).toBeTruthy();
});

test("a file with no history, a failed read and the phases before history is stored", async () => {
  history("ready");
  held.history = async () => info({ commits: 0, files: 0, firstCommit: null, lastChange: null, authors: [], authorsTotal: 0, together: [], togetherTotal: 0 });
  render(<HistoryTab selection={sel} />);
  expect(await screen.findByTestId("history-none")).toBeTruthy();
  cleanup();
  held.history = async () => { throw new Error("no"); };
  const error = vi.spyOn(console, "error").mockImplementation(() => {});
  render(<HistoryTab selection={sel} />);
  expect(await screen.findByText("Could not load the history.")).toBeTruthy();
  error.mockRestore();
  cleanup();
  for (const [phase, text] of [["reading", "still reading"], ["noGit", "no git history"], ["failed", "failed"]] as const) {
    history(phase);
    held.history = async () => { throw new Error("must not ask"); };
    render(<HistoryTab selection={sel} />);
    await waitFor(() => expect(screen.getByTestId("history-state").textContent).toContain(text));
    cleanup();
  }
});

test("a sole author is named as one person, not as a share", async () => {
  history("ready");
  held.history = async () => info({ authorsTotal: 1, authors: [{ name: "Author A", commits: 41, lines: 900, share: 1 }] });
  render(<HistoryTab selection={sel} />);
  expect((await screen.findByTestId("history-summary")).textContent).toContain("One person wrote nearly all of it.");
});
