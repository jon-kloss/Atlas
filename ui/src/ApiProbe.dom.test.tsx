import { expect, test } from "vitest";
import { render, screen } from "@testing-library/react";
import { ApiProbe } from "./ApiProbe";

test("the test page runs with a frozen Object.prototype", () => {
  expect(Object.isFrozen(Object.prototype)).toBe(true);
});

test("a component reads the snapshot through api from the mock", async () => {
  render(<ApiProbe />);
  expect(await screen.findByText("snapshot seq 5")).toBeTruthy();
});
