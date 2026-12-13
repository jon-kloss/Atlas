// Editing in the Code tab (#144) against the mock backend, with real
// CodeMirror views in happy-dom: save outcomes, unsaved state, the prompts,
// changes on disk and the compare view.
import { afterEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import { undo } from "@codemirror/commands";
import { createApi, type Api, type NodeRef } from "../api/client";
import type { SpansFrame } from "../api/frame";
import { createMockBackend } from "../api/mock/index";
import { mockText } from "../api/mock/files";
import { BROKEN, LIB, MAIN } from "../api/mock/overview";
import { applyEvent } from "../state/reduce";
import { createAtlasStore, type AtlasStore } from "../state/store";
import { CodeGuard } from "./CodeGuard";
import { CodeTab } from "./CodeTab";
import { CodeSession } from "./session";
import { MAX_TABS } from "./tabs";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

afterEach(cleanup);

const tick = (ms = 5) => act(async () => void (await new Promise((r) => setTimeout(r, ms))));

/** A mock backend, a store mirroring it, a session, and the Code tab with its guard. */
async function setup(opts: { guard?: boolean; rehighlightMs?: number } = {}) {
  const backend = createMockBackend("inspector");
  const api = createApi(backend);
  held.api = api;
  const store: AtlasStore = createAtlasStore();
  const snapshot = await api.subscribe((envelope) => {
    const mirror = store.getState().mirror;
    if (mirror) store.setState({ mirror: applyEvent(mirror, envelope) });
  });
  store.setState({ mirror: snapshot, connection: "live" });
  const session = new CodeSession(api, undefined, opts.rehighlightMs ?? 5);
  render(
    <div data-panel>
      <CodeTab target={null} session={session} />
      {opts.guard !== false && <CodeGuard session={session} store={store} />}
    </div>,
  );
  await act(async () => session.show(MAIN));
  await tick();
  const view = () => EditorView.findFromDOM(document.querySelector(".code-editor > .cm-editor") as HTMLElement)!;
  const type = (text: string, at = 0) =>
    act(() => view().dispatch({ changes: { from: at, insert: text }, userEvent: "input.type" }));
  const mirror = () => store.getState().mirror!;
  return { backend, api, store, session, view, type, mirror };
}

const dot = () => screen.queryByTestId("unsaved-dot");
const saveKey = (el: Element) => fireEvent.keyDown(el, { key: "s", code: "KeyS", keyCode: 83, ctrlKey: true });

test("an editable file takes edits, several cursors, bracket matching and search", async () => {
  const { view, type } = await setup();
  const v = view();
  expect(v.state.readOnly).toBe(false);
  expect(v.state.facet(EditorState.allowMultipleSelections)).toBe(true);
  await type("x");
  expect(v.state.doc.toString().startsWith("x// src/main.rs")).toBe(true);
  // Mod-f opens search and replace above the text.
  fireEvent.keyDown(v.contentDOM, { key: "f", code: "KeyF", keyCode: 70, ctrlKey: true });
  await waitFor(() => expect(document.querySelector(".cm-search")).not.toBeNull());
  expect(document.querySelector(".cm-search [name=replace]")).not.toBeNull();
  // No completion, lint or format exists.
  expect(document.querySelector(".cm-tooltip-autocomplete, .cm-lint-marker")).toBeNull();
});

test("a new line keeps the indentation of the line above", async () => {
  const { view } = await setup();
  const v = view();
  // Line 2 of main.rs is "    // line 2".
  const line = v.state.doc.line(2);
  act(() => v.dispatch({ selection: { anchor: line.to } }));
  fireEvent.keyDown(v.contentDOM, { key: "Enter", code: "Enter", keyCode: 13 });
  expect(v.state.doc.line(3).text).toBe("    ");
});

test("typing marks the tab unsaved and tells Rust; Ctrl+S saves exactly and clears both", async () => {
  const { backend, view, type, mirror } = await setup();
  expect(dot()).toBeNull();
  await type("// edited\n");
  expect(dot()?.getAttribute("aria-label")).toBe("unsaved");
  // The report to Rust is asynchronous and ordered: wait for it, not a fixed time.
  await waitFor(() => expect(mirror().unsaved).toEqual([MAIN.id]));
  // Undo back to the text on disk: clean again.
  act(() => void undo(view()));
  expect(dot()).toBeNull();
  await waitFor(() => expect(mirror().unsaved).toEqual([]));
  await type("// edited\n");
  await waitFor(() => expect(mirror().unsaved).toEqual([MAIN.id]));
  await act(async () => void saveKey(view().contentDOM));
  await tick();
  expect((await backend.readFile(MAIN.id)).text).toBe(`// edited\n${mockText(MAIN)}`);
  expect(dot()).toBeNull();
  expect(screen.getByTestId("code-note").textContent).toBe("Saved.");
  await waitFor(() => expect(mirror().unsaved).toEqual([]));
});

test("Ctrl+S elsewhere in the panel saves too and is never passed on", async () => {
  const { backend, type } = await setup();
  await type("a");
  const save = screen.getByRole("button", { name: "Save" });
  const event = new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true, cancelable: true });
  const passed = vi.fn();
  window.addEventListener("keydown", passed);
  await act(async () => void save.dispatchEvent(event));
  await tick();
  window.removeEventListener("keydown", passed);
  expect(event.defaultPrevented).toBe(true);
  expect(passed).not.toHaveBeenCalled();
  expect((await backend.readFile(MAIN.id)).text?.startsWith("a//")).toBe(true);
});

test("a save in flight keeps the text it sent: typing meanwhile stays unsaved", async () => {
  const { api, session, type } = await setup();
  let release!: () => void;
  const gate = new Promise<void>((r) => (release = r));
  const inner = api.saveFile;
  api.saveFile = async (...args) => (await gate, inner(...args));
  await type("1");
  const saving = session.save();
  await type("2");
  release();
  await act(async () => void (await saving));
  expect(session.getSnapshot().file?.dirty).toBe(true);
  expect(dot()).not.toBeNull();
});

test("saving after an unseen change on disk is refused as a conflict; nothing is written", async () => {
  // No guard: the change on disk is not seen by the panel.
  const { backend, session, type } = await setup({ guard: false });
  await type("mine ");
  backend.simulateDiskChange(MAIN.id, "theirs\n");
  await act(async () => void (await session.save()));
  expect((await backend.readFile(MAIN.id)).text).toBe("theirs\n");
  const bar = await screen.findByTestId("code-conflict");
  expect(within(bar).getByRole("button", { name: "Reload" })).toBeTruthy();
  expect(within(bar).getByRole("button", { name: "Keep mine" })).toBeTruthy();
  await waitFor(() => expect(within(bar).getByRole("button", { name: "Compare" })).toBeTruthy());
});

test("a refused save says why", async () => {
  const { api, session, type } = await setup();
  api.saveFile = async () => ({ type: "refused", reason: "notWritable" });
  await type("a");
  await act(async () => void (await session.save()));
  expect(screen.getByTestId("code-note").textContent).toBe("Not saved: Atlas cannot write this file.");
  expect(dot()).not.toBeNull();
});

test("a clean tab reloads when the file changes on disk", async () => {
  const { backend, view } = await setup();
  await act(async () => backend.simulateDiskChange(MAIN.id, "changed\nelsewhere\n"));
  await tick(20);
  expect(view().state.doc.toString()).toBe("changed\nelsewhere\n");
  expect(screen.getByTestId("code-note").textContent).toBe("The file changed on disk and was reloaded.");
  expect(dot()).toBeNull();
  expect(screen.queryByTestId("code-conflict")).toBeNull();
});

test("an unsaved tab asks; Reload is one undo step away from the user's text", async () => {
  const { backend, view, type } = await setup();
  await type("mine ");
  const mine = view().state.doc.toString();
  await act(async () => backend.simulateDiskChange(MAIN.id, "theirs\n"));
  await tick(20);
  // Nothing replaced yet.
  expect(view().state.doc.toString()).toBe(mine);
  const bar = screen.getByTestId("code-conflict");
  await act(async () => void fireEvent.click(within(bar).getByRole("button", { name: "Reload" })));
  await tick(20);
  expect(view().state.doc.toString()).toBe("theirs\n");
  expect(dot()).toBeNull();
  expect(screen.queryByTestId("code-conflict")).toBeNull();
  expect(view().hasFocus).toBe(true); // #360: Ctrl+S works again
  act(() => void undo(view()));
  expect(view().state.doc.toString()).toBe(mine);
  expect(dot()).not.toBeNull();
});

test("Keep mine: the next save overwrites the change on disk on purpose", async () => {
  const { backend, view, type } = await setup();
  await type("mine ");
  await act(async () => backend.simulateDiskChange(MAIN.id, "theirs\n"));
  await tick(20);
  const bar = screen.getByTestId("code-conflict");
  await act(async () => void fireEvent.click(within(bar).getByRole("button", { name: "Keep mine" })));
  expect(screen.queryByTestId("code-conflict")).toBeNull();
  expect(view().hasFocus).toBe(true); // #360
  expect(dot()).not.toBeNull();
  await act(async () => void fireEvent.click(screen.getByRole("button", { name: "Save" })));
  await tick();
  expect((await backend.readFile(MAIN.id)).text).toBe(view().state.doc.toString());
  expect(dot()).toBeNull();
});

test("Compare shows the disk text read-only beside the user's; edits there come back; both editors go", async () => {
  const { backend, view, type } = await setup();
  await type("mine ");
  await act(async () => backend.simulateDiskChange(MAIN.id, "theirs\n"));
  await tick(20);
  const bar = screen.getByTestId("code-conflict");
  await waitFor(() => expect(within(bar).getByRole("button", { name: "Compare" })).toBeTruthy());
  await act(async () => void fireEvent.click(within(bar).getByRole("button", { name: "Compare" })));
  const compare = screen.getByTestId("code-compare");
  const editors = compare.querySelectorAll(".cm-editor");
  expect(editors.length).toBe(2);
  const disk = EditorView.findFromDOM(editors[0] as HTMLElement)!;
  const mineView = EditorView.findFromDOM(editors[1] as HTMLElement)!;
  expect(disk.state.readOnly).toBe(true);
  expect(disk.state.doc.toString()).toBe("theirs\n");
  expect(mineView.state.readOnly).toBe(false);
  expect(mineView.state.doc.toString()).toBe(view().state.doc.toString());
  act(() => mineView.dispatch({ changes: { from: 0, insert: "more " }, userEvent: "input.type" }));
  await act(async () => void fireEvent.click(within(bar).getByRole("button", { name: "Back to the editor" })));
  expect(screen.queryByTestId("code-compare")).toBeNull();
  expect(disk.dom.isConnected).toBe(false);
  expect(view().hasFocus).toBe(true); // #360
  expect(view().state.doc.toString().startsWith("more mine ")).toBe(true);
  // The conflict is still open until a choice is made.
  expect(screen.getByTestId("code-conflict")).toBeTruthy();
});

test("a file deleted on disk is marked; Save writes it again", async () => {
  const { backend, view } = await setup();
  await act(async () => backend.simulateDiskChange(MAIN.id, null));
  await tick(20);
  expect(screen.getByTestId("code-note").textContent).toBe("The file was deleted on disk. Save writes it again.");
  await act(async () => void fireEvent.click(screen.getByRole("button", { name: "Save" })));
  await tick();
  expect((await backend.readFile(MAIN.id)).text).toBe(view().state.doc.toString());
});

test("closing an unsaved tab asks: Cancel keeps it, Esc too, Discard closes, Save saves and closes", async () => {
  const { backend, session, type, mirror } = await setup();
  await act(async () => session.show(LIB));
  await act(async () => session.activate(MAIN.id));
  await type("x");
  const close = () => fireEvent.click(screen.getByRole("button", { name: "Close main.rs" }));
  act(() => void close());
  let dialog = screen.getByRole("alertdialog");
  expect(dialog.textContent).toContain("Save changes to main.rs?");
  expect(document.activeElement?.textContent).toBe("Save");
  await act(async () => void fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" })));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(session.getSnapshot().tabs.length).toBe(2);
  act(() => void close());
  dialog = screen.getByRole("alertdialog");
  await act(async () => void fireEvent.keyDown(dialog, { key: "Escape" }));
  expect(screen.queryByRole("alertdialog")).toBeNull();
  expect(session.getSnapshot().tabs.length).toBe(2);
  // Save: written, then closed.
  act(() => void close());
  await act(async () => void fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Save" })));
  await tick();
  expect((await backend.readFile(MAIN.id)).text?.startsWith("x//")).toBe(true);
  expect(session.getSnapshot().tabs.map((t) => t.node)).toEqual([LIB.id]);
  // Discard: closed, nothing written, Rust told.
  await act(async () => session.show(MAIN));
  await type("y");
  await tick();
  expect(mirror().unsaved).toEqual([MAIN.id]);
  act(() => void close());
  await act(async () => void fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Discard" })));
  await tick();
  expect(session.getSnapshot().tabs.map((t) => t.node)).toEqual([LIB.id]);
  expect((await backend.readFile(MAIN.id)).text?.startsWith("y")).toBe(false);
  expect(mirror().unsaved).toEqual([]);
});

test("closing the window with unsaved tabs asks; Cancel keeps it open; Save all saves and closes", async () => {
  const { backend, session, type } = await setup();
  // Nothing unsaved: closes at once.
  expect(backend.simulateCloseRequest()).toBe(true);
  await type("x");
  await tick();
  await act(async () => void backend.simulateCloseRequest());
  await tick();
  const dialog = screen.getByRole("alertdialog");
  expect(dialog.textContent).toContain("Save changes before closing Atlas?");
  expect(dialog.textContent).toContain("main.rs");
  await act(async () => void fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" })));
  expect(backend.closedCount()).toBe(0);
  expect(session.getSnapshot().file?.dirty).toBe(true);
  // Asked again, Save all.
  await act(async () => void backend.simulateCloseRequest());
  await tick();
  await act(async () =>
    void fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Save all" })),
  );
  await tick(20);
  expect((await backend.readFile(MAIN.id)).text?.startsWith("x//")).toBe(true);
  expect(backend.closedCount()).toBe(1);
});

test("Discard all closes the window with the edits unsaved", async () => {
  const { backend, type } = await setup();
  await type("x");
  await tick();
  await act(async () => void backend.simulateCloseRequest());
  await tick();
  await act(async () =>
    void fireEvent.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Discard all" })),
  );
  await tick();
  expect(backend.closedCount()).toBe(1);
  expect((await backend.readFile(MAIN.id)).text).toBe(mockText(MAIN));
});

test("after edits stop the text is highlighted again; an answer for older text is dropped", async () => {
  const { api, view, type } = await setup({ rehighlightMs: 60 });
  const asked: string[] = [];
  const inner = api.highlightText;
  api.highlightText = async (node, text) => (asked.push(text), inner(node, text));
  await type("pub ");
  await type("fn ", 4);
  expect(asked).toEqual([]);
  // One request, for the text after both edits.
  await waitFor(() => expect(asked).toEqual([view().state.doc.toString()]));
  await tick();
  const kw = [...document.querySelectorAll(".tok-keyword")].map((e) => e.textContent);
  expect(kw.slice(0, 2)).toEqual(["pub", "fn"]);
  // A slow answer for text that changed since is not applied.
  let release!: () => void;
  const gate = new Promise<void>((r) => (release = r));
  api.highlightText = async (node, text): Promise<SpansFrame> => (await gate, inner(node, text));
  await type("struct ");
  await tick(90);
  await type("zz");
  release();
  await tick(5);
  const first = document.querySelector(".tok-keyword");
  expect(first?.textContent).not.toBe("zzs");
});

test("read-only files stay read-only: no Save and no edits", async () => {
  const { session, view } = await setup();
  await act(async () => session.show(BROKEN));
  expect(view().state.readOnly).toBe(true);
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
});

test("opening a 21st file never closes an unsaved tab", async () => {
  const { session, type } = await setup();
  await type("x"); // main.rs, the oldest tab, is unsaved
  const ref = (n: number): NodeRef => ({ id: n.toString(16).padStart(16, "0"), kind: "file", name: `f${n}`, path: null });
  // The mock repository has few files: give the session a fake list of extra ones.
  const files = Array.from({ length: MAX_TABS }, (_, i) => ref(0x200 + i));
  const api = held.api;
  const fakeFrame = async (id: string) => ({ ...(await api.readFile(LIB.id)), meta: { ...(await api.statFile(LIB.id)), node: id } });
  const s2 = session as unknown as { api: Api };
  const real = s2.api;
  s2.api = { ...real, openFile: fakeFrame, closeFile: async () => undefined, highlightFile: real.highlightFile.bind(real) } as Api;
  for (const f of files) await act(async () => session.show(f));
  const tabs = session.getSnapshot().tabs.map((t) => t.node);
  expect(tabs.length).toBe(MAX_TABS);
  expect(tabs).toContain(MAIN.id);
  expect(tabs).not.toContain(files[0].id);
});

// Review fixes.

test("changes on disk folded into one event still reach every open file", async () => {
  const { backend, session } = await setup();
  await act(async () => session.show(LIB));
  // Two changes in one go: the guard sees only the last.
  await act(async () => {
    backend.simulateDiskChange(MAIN.id, "main changed\n");
    backend.simulateDiskChange(LIB.id, "lib changed\n");
  });
  await tick(40);
  expect(session.textOf(LIB.id)).toBe("lib changed\n");
  expect(session.textOf(MAIN.id)).toBe("main changed\n");
});

test("a close request made while the guard was away is still asked when it mounts", async () => {
  const backend = createMockBackend("inspector");
  const api = createApi(backend);
  held.api = api;
  const store: AtlasStore = createAtlasStore();
  const snapshot = await api.subscribe((envelope) => {
    const mirror = store.getState().mirror;
    if (mirror) store.setState({ mirror: applyEvent(mirror, envelope) });
  });
  store.setState({ mirror: snapshot, connection: "live" });
  const session = new CodeSession(api, undefined, 5);
  const first = render(
    <div data-panel>
      <CodeTab target={null} session={session} />
      <CodeGuard session={session} store={store} />
    </div>,
  );
  await act(async () => session.show(MAIN));
  const view = EditorView.findFromDOM(document.querySelector(".code-editor > .cm-editor") as HTMLElement)!;
  act(() => view.dispatch({ changes: { from: 0, insert: "x" }, userEvent: "input.type" }));
  await tick();
  first.unmount();
  await act(async () => void backend.simulateCloseRequest());
  await tick();
  render(<CodeGuard session={session} store={store} />);
  await tick();
  expect(screen.getByRole("alertdialog").textContent).toContain("Save changes before closing Atlas?");
});

test("edits made in Compare are dropped by a Reload and kept when the Reload fails", async () => {
  const { api, backend, session, type } = await setup();
  await type("mine ");
  await act(async () => backend.simulateDiskChange(MAIN.id, "theirs\n"));
  await tick(20);
  const base = session.activeText()!;
  const { ChangeSet } = await import("@codemirror/state");
  const edit = ChangeSet.of({ from: 0, insert: "more " }, base.length);
  // Reload fails: the text is unchanged, the edits come back.
  const inner = api.readFile;
  api.readFile = async () => {
    throw new Error("disk gone");
  };
  const err = vi.spyOn(console, "error").mockImplementation(() => undefined);
  expect(await session.reload(MAIN.id)).toBe(false);
  err.mockRestore();
  act(() => session.applyCompareEdits(MAIN.id, base, edit));
  expect(session.activeText()).toBe(`more ${base}`);
  // Reload works: edits made against the old text are dropped.
  api.readFile = inner;
  const base2 = session.activeText()!;
  await act(async () => void (await session.reload(MAIN.id)));
  act(() => session.applyCompareEdits(MAIN.id, base2, ChangeSet.of({ from: 0, insert: "z" }, base2.length)));
  expect(session.activeText()).toBe("theirs\n");
});
