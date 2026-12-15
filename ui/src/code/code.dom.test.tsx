// The Code tab under a frozen Object.prototype (test/setup-dom.ts), with real
// CodeMirror views in happy-dom (which has no layout: positions and scrolling
// are checked through state, not pixels).
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { createApi, type Api, type FileFrame, type FileMeta, type NodeRef } from "../api/client";
import type { SpansFrame } from "../api/frame";
import { createMockBackend } from "../api/mock/index";
import { LOGO, MAIN } from "../api/mock/overview";
import { keyGoesToMap } from "../input/keyRule";
import { applyEvent } from "../state/reduce";
import { atlasStore, createAtlasStore } from "../state/store";
import { Inspector } from "../inspector/Inspector";
import { CodeTab } from "./CodeTab";
import { editorExtensions } from "./editorSetup";
import { spanDecorations } from "./highlight";
import { CodeSession } from "./session";
import { MAX_TABS } from "./tabs";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const ref = (n: number): NodeRef => ({ id: n.toString(16).padStart(16, "0"), kind: "file", name: `f${n}.rs`, path: `src/f${n}.rs` });

function meta(node: string, name: string, text: string, over: Partial<FileMeta> = {}): FileMeta {
  return {
    node, name, len: text.length, lines: text.split("\n").length, encoding: "utf8", lineEnding: "lf",
    readOnly: null, binary: false, hasText: true, textLimit: 64_000_000, diskHash: "0".repeat(64), ...over,
  };
}

/** A session on a fake backend: file `n` holds `text(n)`. */
function fake(text: (id: string) => string = (id) => `// ${id}\nfn main() {}\n`, over: Partial<FileMeta> = {}) {
  const closed: string[] = [];
  const spansFor = (_id: string): SpansFrame => ({
    meta: { count: 1, skipped: null, classNames: ["keyword", "comment"] },
    starts: Uint32Array.of(0),
    ends: Uint32Array.of(2),
    classes: Uint8Array.of(1),
  });
  const frame = (id: string): FileFrame => ({ meta: meta(id, `f${id}`, text(id), over), text: text(id) });
  const api = {
    openFile: async (id: string) => frame(id),
    readFile: async (id: string) => frame(id),
    closeFile: async (id: string) => void closed.push(id),
    highlightFile: async (id: string) => spansFor(id),
    highlightText: async (id: string) => spansFor(id),
    saveFile: async () => ({ type: "saved", diskHash: "1".repeat(64) }),
    setUnsaved: async () => undefined,
    confirmClose: async () => undefined,
  };
  return { session: new CodeSession(api as never), closed, api };
}

function mount(session: CodeSession, target: NodeRef | null = null) {
  return render(
    <div data-panel>
      <CodeTab target={target} session={session} />
    </div>,
  );
}

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
});
afterEach(cleanup);

test("spans line up with CRLF, mixed endings and non-BMP characters", () => {
  // `\n` only separates lines; a lone `\r` stays in the text (the editor
  // holds mixed-ending files with their `\r`, #142).
  const text = "let a = 1;\r\nlet 🙂 = \"x\";\rlet b;\n";
  const state = EditorState.create({ doc: text, extensions: editorExtensions("") });
  expect(state.doc.toString()).toBe(text);
  expect(state.doc.lines).toBe(3);
  const find = (s: string) => ({ start: text.indexOf(s), end: text.indexOf(s) + s.length });
  const kw = [find("let a"), find("let 🙂"), find("let b")].map((r) => ({ start: r.start, end: r.start + 3 }));
  const str = find('"x"');
  const rows = [kw[0], kw[1], str, kw[2]];
  const spans: SpansFrame = {
    meta: { count: rows.length, skipped: null, classNames: ["keyword", "string"] },
    starts: Uint32Array.from(rows.map((r) => r.start)),
    ends: Uint32Array.from(rows.map((r) => r.end)),
    classes: Uint8Array.of(0, 0, 1, 0),
  };
  const set = spanDecorations(spans, state.doc.length);
  const seen: string[] = [];
  set.between(0, state.doc.length, (from, to, deco) => {
    seen.push(`${deco.spec.class}:${text.slice(from, to)}`);
  });
  expect(seen).toEqual(["tok-keyword:let", "tok-keyword:let", 'tok-string:"x"', "tok-keyword:let"]);
  // The emoji is two UTF-16 units: the string span starts after it and the space.
  expect(str.start).toBe(text.indexOf("🙂") + 2 + 3);
});

test("bad rows are skipped, not thrown on", () => {
  const spans: SpansFrame = {
    meta: { count: 4, skipped: null, classNames: ["keyword", "no way"] },
    starts: Uint32Array.of(0, 2, 3, 100),
    ends: Uint32Array.of(2, 2, 5, 120),
    classes: Uint8Array.of(0, 0, 1, 0),
  };
  const seen: Array<[number, number]> = [];
  spanDecorations(spans, 10).between(0, 10, (f, t) => void seen.push([f, t]));
  expect(seen).toEqual([[0, 2]]);
});

test("a read-only file shows its text, keeps `\\r`, and refuses edits", async () => {
  const { session } = fake(() => "a\r\nb\rc\n", { readOnly: "tooManyLines" });
  mount(session);
  await act(async () => session.show(ref(1)));
  const content = document.querySelector(".cm-content") as HTMLElement;
  expect(content.textContent).toContain("a");
  expect(document.querySelector(".cm-specialChar")).not.toBeNull();
  const view = EditorView.findFromDOM(document.querySelector(".cm-editor") as HTMLElement)!;
  expect(view.state.readOnly).toBe(true);
  expect(view.state.doc.toString()).toBe("a\r\nb\rc\n");
});

test("spans arrive after the text and colour it", async () => {
  const { session } = fake();
  mount(session);
  await act(async () => session.show(ref(1)));
  await waitFor(() => expect(document.querySelector(".tok-comment")).not.toBeNull());
  expect(document.querySelector(".tok-comment")!.textContent).toBe("//");
});

test("two files open as tabs; switching keeps each file's text", async () => {
  const { session } = fake();
  mount(session);
  await act(async () => session.show(ref(1)));
  await act(async () => session.show(ref(2)));
  const tabs = within(screen.getByRole("group", { name: "Open files" })).getAllByRole("button").filter((b) => !b.className.includes("close"));
  expect(tabs.map((t) => t.textContent)).toEqual(["f1.rs", "f2.rs"]);
  expect(session.getSnapshot().active).toBe(ref(2).id);
  fireEvent.click(tabs[0]);
  expect(session.getSnapshot().active).toBe(ref(1).id);
  expect(document.querySelector(".cm-content")!.textContent).toContain("0000000000000001");
});

test("the 21st file closes the least recently used tab and its watch", async () => {
  const { session, closed } = fake();
  for (let i = 1; i <= MAX_TABS; i++) await session.show(ref(i));
  await session.show(ref(1)); // touch the oldest
  await session.show(ref(MAX_TABS + 1));
  const snap = session.getSnapshot();
  expect(snap.tabs.length).toBe(MAX_TABS);
  expect(snap.tabs.some((t) => t.node === ref(2).id)).toBe(false);
  expect(snap.tabs.some((t) => t.node === ref(1).id)).toBe(true);
  expect(closed).toEqual([ref(2).id]);
});

test("only the most recent few tabs keep a full editor state", async () => {
  const { session } = fake();
  mount(session);
  for (let i = 1; i <= 8; i++) await act(async () => session.show(ref(i)));
  expect(session.fullStates()).toBe(5);
  // An older tab still has its text, and comes back when shown.
  await act(async () => session.activate(ref(1).id));
  expect(session.textOf(ref(1).id)).toContain("0000000000000001");
});

test("a binary file shows its metadata and no editor", async () => {
  const held2 = createApi(createMockBackend("inspector"));
  held.api = held2;
  await held2.subscribe(() => undefined);
  const session = new CodeSession(held2);
  mount(session);
  await act(async () => session.show(LOGO));
  expect(screen.getByTestId("code-binary").textContent).toContain("logo.png");
  expect((document.querySelector(".code-editor") as HTMLElement).hidden).toBe(true);
});

test("a read-only reason is shown above the text", async () => {
  const api = createApi(createMockBackend("inspector"));
  await api.subscribe(() => undefined);
  const session = new CodeSession(api);
  mount(session);
  const broken = (await api.getSnapshot()) && { id: "0000000000000052", kind: "file", name: "broken.rs", path: "src/broken.rs" } as NodeRef;
  await act(async () => session.show(broken));
  expect(screen.getByTestId("code-reason").textContent).toBe("Read-only: the file has over 100,000 lines.");
  expect(document.querySelector(".cm-content")).not.toBeNull();
});

test("keys typed in the editor are not forwarded to the map", async () => {
  const { session } = fake();
  mount(session);
  await act(async () => session.show(ref(1)));
  const content = document.querySelector(".cm-content") as HTMLElement;
  const surface = document.createElement("div");
  document.body.append(surface);
  const where = { surface, body: document.body, others: [document.documentElement, document] };
  const seen: boolean[] = [];
  window.addEventListener("keydown", (e) => seen.push(keyGoesToMap(e.target, where)));
  fireEvent.keyDown(content, { key: "ArrowDown" });
  fireEvent.keyDown(content, { key: "w" });
  expect(seen).toEqual([false, false]);
  expect(content.closest("[data-panel]")).not.toBeNull();
});

// The inspector's use of the tab.

async function inspector() {
  const api = createApi(createMockBackend("inspector"));
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await act(async () => void (await new Promise((r) => setTimeout(r, 10))));
  render(<Inspector />);
  return api;
}

test("selecting a symbol opens its file in the Code tab, scrolled to its first line", async () => {
  const api = await inspector();
  const { codeSession } = await import("./session");
  const scroll = vi.spyOn(codeSession, "scrollToLine");
  await act(async () => {
    await api.select(MAIN.id);
    await new Promise((r) => setTimeout(r, 10));
  });
  fireEvent.click(await screen.findByRole("button", { name: "Show code" }));
  await waitFor(() => expect(document.querySelector(".cm-content")?.textContent).toContain("src/main.rs"));
  await act(async () => {
    await api.select("0000000000000105"); // main, line 44
    await new Promise((r) => setTimeout(r, 20));
  });
  await waitFor(() => expect(scroll).toHaveBeenCalledWith(44));
});

test("reaching the Code zoom level switches to the Code tab", async () => {
  const api = await inspector();
  await act(async () => {
    await api.select(MAIN.id);
    await new Promise((r) => setTimeout(r, 10));
  });
  expect(screen.getByRole("tab", { name: "Overview" }).getAttribute("aria-selected")).toBe("true");
  await act(async () => {
    await api.zoomInto(MAIN.id);
    await api.zoomInto(MAIN.id);
    await new Promise((r) => setTimeout(r, 30));
  });
  await waitFor(() => expect(screen.getByRole("tab", { name: "Code" }).getAttribute("aria-selected")).toBe("true"));
});

test("two overlapping requests for one file open and watch it once", async () => {
  const { session, api } = fake();
  let opens = 0;
  const inner = api.openFile;
  api.openFile = async (id: string) => (opens++, inner(id));
  await Promise.all([session.show(ref(1)), session.show(ref(1))]);
  expect(opens).toBe(1);
  expect(session.getSnapshot().tabs.length).toBe(1);
});

const many = (id: string) => `// ${id}\n${Array.from({ length: 50 }, (_, i) => `line ${i + 2}`).join("\n")}\n`;

test("a jump marks its line, puts the cursor there, says the line, and ends with the cursor (#601)", async () => {
  // happy-dom has no layout: give the editor a height so the scroll is applied once, as in a browser.
  const height = vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(300);
  onTestFinished(() => height.mockRestore());
  const { session } = fake(many);
  mount(session);
  await act(async () => session.show(ref(1), 20));
  const marked = () => document.querySelectorAll(".cm-jump-line");
  await waitFor(() => expect(marked().length).toBe(1));
  expect(marked()[0].textContent).toBe("line 20");
  expect(document.querySelector(".cm-jump-gutter")?.textContent).toBe("20");
  const view = EditorView.findFromDOM(document.querySelector(".cm-editor") as HTMLElement)!;
  expect(view.state.doc.lineAt(view.state.selection.main.head).number).toBe(20);
  expect(screen.getByTestId("code-note").textContent).toBe("Line 20.");
  // Another request moves the mark.
  await act(async () => session.show(ref(1), 3));
  await waitFor(() => expect(marked()[0]?.textContent).toBe("line 3"));
  expect(marked().length).toBe(1);
  expect(screen.getByTestId("code-note").textContent).toBe("Line 3.");
  // A cursor move ends the mark and its note.
  act(() => view.dispatch({ selection: { anchor: 40 }, userEvent: "select" }));
  await waitFor(() => expect(marked().length).toBe(0));
  expect(screen.getByTestId("code-note").textContent).toBe("");
  // A line past the end marks the last line.
  await act(async () => session.show(ref(1), 9999));
  await waitFor(() => expect(marked().length).toBe(1));
});
