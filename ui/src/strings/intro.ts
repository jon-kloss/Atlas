// Text of the feature introductions (#368, decision 0039). The shared
// mechanism is ui/src/intro/*; it shows each introduction once, the first
// time the user reaches the control it explains. Texts that merged stories
// left in strings.ts and the per-feature files are used where they are;
// what is here covers the features that had none.
//
// Each introduction is a title and one or two lines: what it is for and
// how to use it (levels 1 and 2), then, where it fits, the question about
// this repository it answers (level 3). Repository text never goes in
// here; it is inserted as text where it is shown.

export const introStrings = {
  /** The card's accessible name. */
  region: "Introduction to this feature",
  gotIt: "Got it",
  /** Marks every introduction as seen. */
  skipAll: "Skip all tips",
  /** The card's hint for the keyboard. */
  escapeHint: "Escape closes this",

  title: {
    lensSize: "Size lens",
    lensStructure: "Structure lens",
    lensDependencies: "Dependencies lens",
    lensCycles: "Cycles lens",
    lensUnused: "Unused lens",
    legend: "The legend",
    inspector: "The inspector",
    codeTab: "The Code tab",
    connectionsTab: "The Connections tab",
    minimap: "The minimap",
    breadcrumb: "Where you are",
    search: "Search",
    mode2d: "2D view",
    blastRadius: "Blast radius",
    pathBetween: "Path between",
    cycles: "Cycles",
    unused: "Unused",
    export: "Export",
    scip: "SCIP index",
    highways: "Highways",
  },

  lensSize: [
    "Which parts hold the most code? Taller towers have more lines.",
    "A very large part is a place to look at how it is split up.",
  ],
  legend: [
    "The legend says how to read the map for the lens you chose: what colour and height mean, and what each shape is.",
    "It changes when the lens does. Use it before drawing a conclusion from a colour.",
  ],
  inspector: [
    "This panel describes what you selected: its size, what is in it and what it connects to. Select anything on the map to fill it.",
    "Pick a part of the map and ask what it is for, and what it holds.",
  ],
  codeTab: [
    "Read the selected file here. You can edit and save it, or press Open in editor to continue in your own editor.",
    "Read the code of the thing you have just found on the map.",
  ],
  minimap: [
    "The whole city from above; the frame is your view. Click or drag to move the view, or focus it and use the arrow keys.",
    "See where you are in the repository and how much is still unexplored.",
  ],
  breadcrumb: [
    "This is where you are, from the whole repository down to a file. Click a level to zoom to it.",
    "The path in the bar is the place of what you are looking at in the repository.",
  ],
  search: [
    "Find a file or symbol by name, or type a command such as 2D, Fit or a lens. Press Enter to fly there.",
    "Search finds a place by name. With the box empty it lists the landmarks: the files most of the code depends on.",
  ],
  mode2d: [
    "A flat view straight down on the city, easier to read for layout and sizes. Press 2 again to go back to 3D.",
    "Use it to compare the sizes of districts without perspective.",
  ],
  export: [
    "Save the list you are looking at as a CSV or JSON file, to keep it or to open it in a spreadsheet.",
  ],
  scip: [
    "Exact connections for the files this index covers; the other files keep the connections Atlas found by static analysis.",
  ],
} as const;
