import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createApi, type Api } from "../api/client";
import { createMockBackend } from "../api/mock/index";
import { atlasStore, createAtlasStore } from "../state/store";
import { applyEvent } from "../state/reduce";
import { Inspector } from "../inspector/Inspector";
import { OpenInEditor } from "../inspector/OpenInEditor";
import { OpenInEditorKey } from "./OpenInEditorKey";
import { editorNotice, registerCursorProvider } from "./openInEditor";

const held = vi.hoisted(() => ({ api: undefined as unknown as Api }));
vi.mock("../api/client", async (original) => ({
  ...(await original<typeof import("../api/client")>()),
  api: new Proxy({}, { get: (_t, k) => (held.api as never)[k] }),
}));

const id = (n: number) => n.toString(16).padStart(16, "0");
type Call = { node: string; line: number | null; column: number | null };
const g = globalThis as { __atlasEditorCalls?: Call[]; __atlasEditorFails?: boolean };

async function open() {
  const api = createApi(createMockBackend("inspector"));
  held.api = api;
  const snapshot = await api.subscribe((envelope) => {
    const mirror = atlasStore.getState().mirror;
    if (mirror) atlasStore.setState({ mirror: applyEvent(mirror, envelope) });
  });
  atlasStore.setState({ mirror: snapshot, connection: "live" });
  await act(async () => {
    await new Promise((r) => setTimeout(r, 10));
  });
  render(
    <>
      <OpenInEditorKey />
      <Inspector />
    </>,
  );
  return api;
}

async function select(api: Api, node: string) {
  await act(async () => {
    await api.select(node);
    await new Promise((r) => setTimeout(r, 10));
  });
}

const press = async (init: KeyboardEventInit) => {
  await act(async () => {
    fireEvent.keyDown(document.body, { key: "Enter", ...init });
    await new Promise((r) => setTimeout(r, 5));
  });
};

beforeEach(() => {
  atlasStore.setState(createAtlasStore().getState());
  g.__atlasEditorCalls = [];
  g.__atlasEditorFails = false;
  editorNotice.set(null);
});
afterEach(cleanup);

test("the button opens the selected file and has an accessible name", async () => {
  const api = await open();
  await select(api, id(1));
  const button = await screen.findByRole("button", { name: "Open in editor" });
  expect((button as HTMLButtonElement).disabled).toBe(false);
  await act(async () => {
    fireEvent.click(button);
    await new Promise((r) => setTimeout(r, 5));
  });
  expect(g.__atlasEditorCalls).toEqual([{ node: id(1), line: null, column: null }]);
});

test("Ctrl+Enter and Cmd+Enter open the selection; plain Enter and Shift+Ctrl+Enter do not", async () => {
  const api = await open();
  await select(api, id(1));
  await press({});
  await press({ ctrlKey: true, shiftKey: true });
  expect(g.__atlasEditorCalls).toEqual([]);
  await press({ ctrlKey: true });
  await press({ metaKey: true });
  expect(g.__atlasEditorCalls?.map((c) => c.node)).toEqual([id(1), id(1)]);
});

test("nothing is selected: the key does nothing", async () => {
  await open();
  await press({ ctrlKey: true });
  expect(g.__atlasEditorCalls).toEqual([]);
});

test("the code panel's cursor position is passed through", async () => {
  const api = await open();
  await select(api, id(1));
  const off = registerCursorProvider(() => ({ line: 14, column: 6 }));
  await press({ ctrlKey: true });
  off();
  expect(g.__atlasEditorCalls).toEqual([{ node: id(1), line: 14, column: 6 }]);
});

test("the code panel's cursor opens its own file, even inside a typing field", async () => {
  const api = await open();
  await select(api, id(1));
  const off = registerCursorProvider(() => ({ node: id(2), line: 3, column: 4 }));
  const field = document.createElement("div");
  field.setAttribute("contenteditable", "true");
  document.body.append(field);
  await act(async () => {
    fireEvent.keyDown(field, { key: "Enter", ctrlKey: true });
    await new Promise((r) => setTimeout(r, 5));
  });
  off();
  field.remove();
  expect(g.__atlasEditorCalls).toEqual([{ node: id(2), line: 3, column: 4 }]);
});

test("a failed launch shows one message until it is dismissed", async () => {
  const api = await open();
  await select(api, id(1));
  g.__atlasEditorFails = true;
  await press({ ctrlKey: true });
  expect(editorNotice.get()).toBe("Could not open VS Code. Is it installed?");
});

test("a module or district gets a disabled button with its reason", () => {
  render(<OpenInEditor node={{ id: id(9), kind: "module", name: "src", path: "src" }} />);
  const button = screen.getByRole("button", { name: "Open in editor" }) as HTMLButtonElement;
  expect(button.disabled).toBe(true);
  expect(button.getAttribute("title")).toMatch(/file or a symbol/);
  expect(button.getAttribute("aria-describedby")).toBeTruthy();
  expect(document.getElementById(button.getAttribute("aria-describedby") ?? "")?.textContent).toMatch(
    /file or a symbol/,
  );
});
