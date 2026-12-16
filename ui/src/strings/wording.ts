/** Counts and wording that follow the state (#542). Repository text is never put in here as HTML. */
import type { ZoomLevel } from "../api/bindings.ts";

/** Tools opens showing its tools and waits for a pick (#542, item 4). */
export const toolsStartStrings = {
  choose: "Choose a tool to begin. Nothing on the map changes until you do.",
};

/** What the legend says in place of colours when there are none, by index state (#542, item 6). */
export const legendNoValuesStrings = {
  noRepo: "Open a repository to see colours here.",
  indexing: "Colours appear when the index is ready.",
  error: "No colours: indexing stopped before there was an index to colour.",
};

/** The blast radius's name on the legend: it lights the selection too (#542, item 3). */
export const blastLabel = (name: string, depth: number): string =>
  `Blast radius: ${name} and what depends on it, depth ${depth}`;

/** The zoom ladder's tooltips in plain words (#542, item 7; decision 0039 level 1). */
const LEVEL_WORDS: Record<ZoomLevel, string> = {
  systems: "the whole project, one district per part",
  modules: "the folders inside each district",
  files: "one building for each file",
  symbols: "the functions and types inside a file",
  code: "the source text itself",
};
const LEVEL_NAMES: Record<ZoomLevel, string> = {
  systems: "Systems",
  modules: "Modules",
  files: "Files",
  symbols: "Symbols",
  code: "Code",
};

export const levelTitle = (level: ZoomLevel, number: number, available: boolean): string =>
  available
    ? `Level ${number}, ${LEVEL_NAMES[level]}: ${LEVEL_WORDS[level]}`
    : `Level ${number}, ${LEVEL_NAMES[level]}: not available. This project is small, so it starts below this level.`;
