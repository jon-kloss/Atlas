// The introduction card (#368): none before the user acts, one at a time,
// once each, closed by Escape, Got it or Skip all tips, and never over the tour.
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createMockBackend } from "../api/mock/index";
import { atlasStore, createAtlasStore } from "../state/store";
import { tourStore, createTourStore } from "../tour/store";
import { createIntroStore } from "./store";
import { INTRO_IDS } from "./registry";
import { IntroHost } from "./IntroHost";

const settle = () =>
  act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });

let marked: string[][] = [];
function setup(seen: string[] | "fails" = []) {
  const store = createIntroStore({
    load: () => (seen === "fails" ? Promise.reject(new Error("no")) : Promise.resolve(seen)),
    mark: async (ids) => void marked.push([...ids]),
    blocked: () => tourStore.getState().tour.status !== "off",
    allIds: INTRO_IDS,
  });
  render(
    <>
      <div className="inspector-tabs">
        <button className="inspector-tab" id="p-tab-code" type="button">
          Code
        </button>
      </div>
      <div role="radiogroup">
        <input type="radio" name="lens" value="cycles" aria-label="cycles" />
        <input type="radio" name="lens" value="unused" aria-label="unused" />
      </div>
      <IntroHost store={store} />
    </>,
  );
  return store;
}

beforeEach(async () => {
  marked = [];
  atlasStore.setState(createAtlasStore().getState());
  tourStore.setState(createTourStore().getState());
  const snapshot = await createMockBackend("small").getSnapshot();
  atlasStore.setState({ mirror: snapshot, connection: "live" });
});
afterEach(cleanup);

const card = () => screen.queryByTestId("intro-card");
const act1 = (fn: () => void) => act(async () => void fn());

test("nothing shows before the user has done something, then the first touch shows one", async () => {
  setup();
  await settle();
  expect(card()).toBeNull();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("cycles")));
  expect(card()?.getAttribute("data-intro")).toBe("lens.cycles");
  expect(card()?.textContent).toContain("Do files depend on each other in a loop?");
  expect(marked).toEqual([["lens.cycles"]]);
});

test("one at a time and once each; Got it closes, and the same control stays quiet", async () => {
  setup();
  await settle();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("cycles")));
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("unused")));
  expect(card()?.getAttribute("data-intro")).toBe("lens.cycles");
  await act1(() => fireEvent.click(screen.getByRole("button", { name: "Got it" })));
  expect(card()).toBeNull();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("cycles")));
  expect(card()).toBeNull();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("unused")));
  expect(card()?.getAttribute("data-intro")).toBe("lens.unused");
  expect(marked).toEqual([["lens.cycles"], ["lens.unused"]]);
});

test("keyboard: focus reaches a control, Escape closes the card and takes no focus", async () => {
  setup();
  await settle();
  await act1(() => fireEvent.keyDown(document.body, { key: "Tab" }));
  const code = screen.getByRole("button", { name: "Code" });
  await act1(() => code.focus());
  expect(card()?.getAttribute("data-intro")).toBe("tab.code");
  expect(document.activeElement).toBe(code);
  await act1(() => fireEvent.keyDown(document.body, { key: "Escape" }));
  expect(card()).toBeNull();
});

test("the card is announced politely and is named", async () => {
  setup();
  await settle();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("unused")));
  expect(screen.getByRole("status").textContent).toContain("Unused lens.");
  expect(screen.getByRole("region", { name: "Introduction to this feature" })).toBeTruthy();
});

test("Skip all tips marks every introduction seen", async () => {
  setup();
  await settle();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("cycles")));
  await act1(() => fireEvent.click(screen.getByRole("button", { name: "Skip all tips" })));
  expect(card()).toBeNull();
  expect(marked[1]).toEqual([...INTRO_IDS]);
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("unused")));
  expect(card()).toBeNull();
});

test("introductions seen in an earlier session do not show; an unreadable list shows none", async () => {
  setup(["lens.cycles"]);
  await settle();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("cycles")));
  expect(card()).toBeNull();
  cleanup();
  vi.spyOn(console, "warn").mockImplementation(() => {});
  setup("fails");
  await settle();
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("unused")));
  expect(card()).toBeNull();
});

test("none while the tour is open", async () => {
  setup();
  await settle();
  tourStore.setState({ tour: { status: "running", stop: 0 } });
  await act1(() => fireEvent.pointerDown(screen.getByLabelText("cycles")));
  expect(card()).toBeNull();
});

test("state: a selection made after the user acted shows the inspector once; one already there does not", async () => {
  const file = { id: "0000000000000081", kind: "file", name: "main.rs", path: "app/src/main.rs" } as const;
  atlasStore.setState((s) => ({ mirror: s.mirror ? { ...s.mirror, selection: file } : s.mirror }));
  setup();
  await settle();
  await act1(() => fireEvent.keyDown(document.body, { key: "a" }));
  await settle();
  expect(card()).toBeNull();
  await act1(() => atlasStore.setState((s) => ({ mirror: s.mirror ? { ...s.mirror, selection: null } : s.mirror })));
  await act1(() => atlasStore.setState((s) => ({ mirror: s.mirror ? { ...s.mirror, selection: file } : s.mirror })));
  await settle();
  expect(card()?.getAttribute("data-intro")).toBe("inspector");
});

test("an element that appears after the user acted shows its introduction", async () => {
  setup();
  await settle();
  await act1(() => fireEvent.keyDown(document.body, { key: "a" }));
  await act1(() => {
    const tool = document.createElement("section");
    tool.className = "tool-cycles";
    document.body.appendChild(tool);
  });
  await settle();
  expect(card()?.getAttribute("data-intro")).toBe("tool.cycles");
  expect(card()?.textContent).toContain("Choose a ring");
});
