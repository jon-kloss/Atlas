import { describe, expect, it } from "vitest";

function helper() {}

describe("x", () => {
  it("works", () => {
    expect(helper()).toBeUndefined();
  });
});
