import test from "node:test";
import assert from "node:assert/strict";
import { CATEGORY_COUNT, THEMES, applyTheme, categoryColour, parseTheme } from "./theme.ts";

const OKABE_ITO = [
  "#E69F00",
  "#56B4E9",
  "#009E73",
  "#F0E442",
  "#0072B2",
  "#D55E00",
  "#CC79A7",
  "#9AA3B2",
];

test("the first eight categories are the token colours, in order, with no label needed", () => {
  assert.equal(CATEGORY_COUNT, OKABE_ITO.length);
  for (let i = 0; i < 8; i++) {
    assert.deepEqual(categoryColour(i), { colour: `var(--cat-${i})`, needsLabel: false });
  }
});

test("the ninth and later reuse the set at 60% saturation and need a label", () => {
  for (const i of [8, 9, 15, 16, 100]) {
    const c = categoryColour(i);
    assert.equal(c.needsLabel, true, `index ${i}`);
    assert.match(c.colour, new RegExp(`^oklch\\(from var\\(--cat-${i % 8}\\) l calc\\(c \\* 0\\.6\\) h\\)$`));
  }
  assert.notEqual(categoryColour(8).colour, categoryColour(0).colour);
});

test("a bad index is the first category", () => {
  for (const i of [-1, 1.5, Number.NaN, Infinity]) {
    assert.deepEqual(categoryColour(i), categoryColour(0));
  }
});

test("parseTheme accepts the two names and defaults to night", () => {
  assert.deepEqual(THEMES, ["night", "blueprint"]);
  assert.equal(parseTheme("blueprint"), "blueprint");
  assert.equal(parseTheme("night"), "night");
  for (const v of [undefined, null, "Blueprint", "dark", 3]) {
    assert.equal(parseTheme(v), "night");
  }
});

test("applyTheme sets data-theme on the given root", () => {
  const root = { dataset: {} as Record<string, string> } as unknown as HTMLElement;
  applyTheme("blueprint", root);
  assert.equal(root.dataset.theme, "blueprint");
  applyTheme("night", root);
  assert.equal(root.dataset.theme, "night");
});
