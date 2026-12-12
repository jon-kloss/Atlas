// The string catalogue (SDD 17.6: "All strings live in one catalogue").
// Visible text of the interface comes from here, so a later translation has
// one place to start. Created by #135; earlier stories' text is not moved
// yet. Add a block per area; strings that depend on a count are functions.
//
// Kept free of enums and other non-erasable syntax (Node type stripping).

/** Tool rail and the Lenses panel (#135). */
export const rail = {
  label: "Tool rail",
  lenses: "Lenses",
  lensesPanel: "Lenses",
  lensesGroup: "Lens",
  lensesHint: "Choose what colour and height show on the map.",
  loading: "Loading lenses…",
  loadFailed: "The lenses could not be listed.",
};

/** Legend, bottom left (#135, SDD 9). */
export const legend = {
  label: "Legend",
  lens: "Lens",
  scaleLow: "Fewer",
  scaleHigh: "More",
  noValues: "Colours appear when the index is ready.",
  unitList: "Units",
  /** "and 3 more" after the chips. */
  more: (n: number): string => `and ${n} more`,
  /** The colour bar's range, e.g. "3 to 2,480 lines". */
  range: (min: string, max: string, unit: string): string => `${min} to ${max} ${unit}`,
  /** The bar's accessible name. */
  barLabel: (unit: string): string => `Colour scale in ${unit}, light is fewer`,
  shapes: "Shapes",
};

/** The building shapes by kind of file (SDD 4.1). */
export const shapes = {
  heading: "Shape shows the kind of file",
  tower: "Tower: source code",
  testTower: "Tower with hatched roof: tests",
  hall: "Hall: data definitions",
  tile: "Tile: configuration",
  drum: "Drum: assets",
  slab: "Slab: documentation",
  ghost: "Ghost: generated or vendored",
};
