import { render } from "./app";

test("render", () => {
  expect(render({ title: "x" })).toBe("<h1>x</h1>");
});
