// The legend's focus line (#536, SDD 6.5): what the selection lights, the
// Possible toggle and Clear; it takes the first line's place while lit.
import { afterEach, expect, test, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { FocusLinks, LensInfo, NodeRef } from "../../api/client";
import { SMALL_UNITS, mockLenses } from "../../api/mock/fixture";
import { createMockBackend } from "../../api/mock";
import { LegendView } from "./Legend";
import { FocusLine, focusSummary } from "./FocusLine";

afterEach(cleanup);

const structure: LensInfo = mockLenses(SMALL_UNITS)[0];
const node: NodeRef = { id: "0000000000000001", kind: "file", name: "main.rs", path: "src/main.rs" };
const focus = (over: Partial<NonNullable<FocusLinks["lit"]>> = {}, includePossible = false): FocusLinks => ({
  includePossible,
  lit: { node: node.id, uses: 3, usedBy: 1, ribbons: 4, grouped: false, symbol: false, ...over },
});

test("the line says what the selection uses, what uses it, and what is dimmed", () => {
  render(
    <LegendView
      lens={structure}
      active="structure"
      highlight={{ label: "main.rs", lit: 5, districts: 1, notOnMap: 0, generation: 1 }}
      focus={<FocusLine focus={focus()} selection={node} />}
    />,
  );
  const legend = screen.getByRole("group", { name: "Legend" });
  const line = within(legend).getByTestId("legend-focus");
  expect(line.textContent).toContain(
    "main.rs. Lit: what this uses (3 files) and what uses it (1 file). Dimmed: everything else.",
  );
  // The plain highlight line gives way to it: its live region stays, empty.
  expect(within(legend).getByTestId("legend-highlight").textContent).toBe("");
  expect(line.querySelector('[aria-live="polite"]')).toBeTruthy();
});

test("grouped connections and a symbol's stand-in file are said", () => {
  expect(focusSummary(focus({ grouped: true, uses: 1200 }).lit!)).toBe(
    "Lit: what this uses (1,200 files) and what uses it (1 file). Dimmed: everything else. Weaker connections are grouped by district.",
  );
  const symbol: NodeRef = { ...node, kind: "symbol", name: "run" };
  const { rerender } = render(<FocusLine focus={focus()} selection={symbol} />);
  expect(screen.getByTestId("legend-focus").textContent).toContain("Shown for its file");
  rerender(<FocusLine focus={focus({ symbol: true })} selection={symbol} />);
  expect(screen.getByTestId("legend-focus").textContent).not.toContain("Shown for its file");
});

test("the name is repository text, never markup", () => {
  render(<FocusLine focus={focus()} selection={{ ...node, name: "<b>x</b>" }} />);
  const line = screen.getByTestId("legend-focus");
  expect(line.querySelector("b")).toBeNull();
  expect(line.textContent).toContain("<b>x</b>");
});

test("the toggle and Clear call back; nothing lit draws nothing", () => {
  const onPossible = vi.fn();
  const onClear = vi.fn();
  const { container, rerender } = render(
    <FocusLine focus={focus()} selection={node} onPossible={onPossible} onClear={onClear} />,
  );
  const toggle = screen.getByTestId("legend-focus-possible");
  expect((toggle as HTMLInputElement).checked).toBe(false);
  fireEvent.click(toggle);
  expect(onPossible).toHaveBeenCalledWith(true);
  fireEvent.click(screen.getByRole("button", { name: "Clear focus" }));
  expect(onClear).toHaveBeenCalledTimes(1);
  rerender(<FocusLine focus={{ includePossible: true, lit: null }} selection={node} />);
  expect(container.textContent).toBe("");
});

test("the mock: a selection lights its connections over a kept set, Possible adds one, Clear brings the set back", async () => {
  const b = createMockBackend("links", (run) => run());
  const snap = () => b.getSnapshot();
  await b.setHighlight("Search: f", ["0000000000000003"]);
  expect((await snap()).focusLinks.lit).toBeNull();
  await b.select("0000000000000001");
  let s = await snap();
  expect(s.focusLinks.lit).toMatchObject({ uses: 1, usedBy: 1 });
  expect(s.highlight?.lit).toBe(2);
  await b.setFocusPossible(true);
  s = await snap();
  expect(s.focusLinks).toMatchObject({ includePossible: true, lit: { uses: 2 } });
  await b.clearSelection();
  s = await snap();
  expect(s.focusLinks.lit).toBeNull();
  expect(s.highlight?.label).toBe("Search: f");
  // The page's set cleared: the focus would light again on a selection.
  await b.clearHighlight();
  expect((await snap()).highlight).toBeNull();
});
