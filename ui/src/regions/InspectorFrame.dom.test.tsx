import { StrictMode } from "react";
import { afterEach, expect, test } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { InspectorFrame } from "./InspectorFrame";

afterEach(cleanup);

const frame = (collapsed: boolean) => (
  <StrictMode>
    <InspectorFrame width={420} windowWidth={1280} collapsed={collapsed} onWidth={() => {}} onCollapsed={() => {}} />
  </StrictMode>
);

test("focus stays off the collapse button on load, even with effects run twice (#487)", () => {
  render(frame(false));
  expect(document.activeElement).not.toBe(screen.getByRole("button", { name: "Collapse inspector" }));
});

test("collapsing moves focus to the button that now expands", () => {
  const { rerender } = render(frame(false));
  rerender(frame(true));
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Expand inspector" }));
});
