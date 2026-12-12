// Theme and category colours (SDD 4.4). The colour values live in
// styles/tokens.css; this file only switches the theme and picks a category
// colour. Free of React and of non-erasable TypeScript syntax so Node's test
// runner can load it (src/theme.test.ts).

import type { ThemeName } from "./shell.ts";

export type { ThemeName };

export const THEMES: readonly ThemeName[] = ["night", "blueprint"];

/** Reads a theme name from untrusted input; anything else is `night`. */
export function parseTheme(value: unknown): ThemeName {
  return value === "blueprint" ? "blueprint" : "night";
}

/** Makes `theme` the page's theme: `data-theme` on the root element. */
export function applyTheme(theme: ThemeName, root: HTMLElement = document.documentElement): void {
  if (root.dataset.theme !== theme) root.dataset.theme = theme;
}

/** How many category colours there are before they repeat. */
export const CATEGORY_COUNT = 8;

export interface CategoryColour {
  /** A CSS colour: a token reference for the first eight, else a mix. */
  colour: string;
  /** The category must also carry a text label (SDD 4.4, 17.4). */
  needsLabel: boolean;
}

/**
 * The colour of category `index` (districts, owners, languages): the eight
 * Okabe-Ito colours in order, then the same set again at 60% saturation with
 * `needsLabel` set. Colour is never the only carrier of a category (SDD 17.4),
 * and from the ninth on it is not even distinct, so a label is required.
 */
export function categoryColour(index: number): CategoryColour {
  const i = Number.isInteger(index) && index >= 0 ? index : 0;
  const slot = `var(--cat-${i % CATEGORY_COUNT})`;
  if (i < CATEGORY_COUNT) return { colour: slot, needsLabel: false };
  // 60% of the colour's saturation: CSS relative colour syntax scales the
  // chroma and keeps lightness and hue (Chromium 119+, WebKit 16.4+).
  return {
    colour: `oklch(from ${slot} l calc(c * 0.6) h)`,
    needsLabel: true,
  };
}
