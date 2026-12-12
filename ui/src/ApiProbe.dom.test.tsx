import { expect, test } from "vitest";
import { render, screen } from "@testing-library/react";
import { ApiProbe } from "./ApiProbe";
import { api } from "./api/client";
import { connect } from "./state/store";

test("the test page runs with a frozen Object.prototype", () => {
  expect(Object.isFrozen(Object.prototype)).toBe(true);
});

test("a component reads the mirrored state from the store over the mock", async () => {
  // No shell here: `api` is the mock, small scenario (snapshot 5, then a
  // lens change at 7).
  render(<ApiProbe />);
  await connect(api);
  expect(await screen.findByText("seq 7, lens size, repository small")).toBeTruthy();
});
