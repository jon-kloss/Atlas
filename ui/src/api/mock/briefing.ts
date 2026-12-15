// The mock's first-open commands (#367): a made-up briefing for the
// `briefing` scenario and the first-open record kept in memory. Invented
// data only: no real repository text and no author names.
//
// Scenarios without a briefing answer `notFound` for it and say the first
// open was already seen, so the panel and the first view stay out of them.

import type { Briefing, FirstOpen, NodeRef } from "../bindings.ts";
import { ApiFailure } from "../backend.ts";
import type { BriefingApi } from "../briefing.ts";

const file = (n: number, name: string, path: string): NodeRef => ({
  id: n.toString(16).padStart(16, "0"),
  kind: "file",
  name,
  path,
});

/** The briefing scenario's nodes: two districts, a README, a docs folder and their files. */
export const BRIEFING_APP: NodeRef = { id: "0000000000000070", kind: "unit", name: "app", path: "app" };
export const BRIEFING_CORE: NodeRef = { id: "0000000000000071", kind: "unit", name: "core", path: "core" };
export const BRIEFING_DOCS: NodeRef = { id: "0000000000000072", kind: "module", name: "docs", path: "docs" };
export const BRIEFING_README = file(0x80, "README.md", "README.md");
export const BRIEFING_MAIN = file(0x81, "main.rs", "app/src/main.rs");
export const BRIEFING_CLI = file(0x82, "cli.rs", "app/src/cli.rs");
export const BRIEFING_LIB = file(0x83, "lib.rs", "core/src/lib.rs");
export const BRIEFING_STORE = file(0x84, "store.rs", "core/src/store.rs");
export const BRIEFING_PARSE = file(0x85, "<b>parse</b>.rs", "core/src/<b>parse</b>.rs");

export const BRIEFING_NODES: NodeRef[] = [
  BRIEFING_APP,
  BRIEFING_CORE,
  BRIEFING_DOCS,
  BRIEFING_README,
  BRIEFING_MAIN,
  BRIEFING_CLI,
  BRIEFING_LIB,
  BRIEFING_STORE,
  BRIEFING_PARSE,
];

/** The made-up briefing. The quote holds markup, which must show as text. */
export const MOCK_BRIEFING: Briefing = {
  short: ["whatThisIs", "parts", "frontDoor"],
  rows: [
    {
      kind: "whatThisIs",
      quote: {
        file: BRIEFING_README,
        lines: [3, 4],
        field: null,
        text: "A small <b>made-up</b> tool that reads notes and keeps them in a store.",
        cut: false,
      },
      lines: [],
      places: [BRIEFING_README],
      missing: null,
    },
    {
      kind: "parts",
      quote: null,
      lines: ["6 files in 2 crates.", "The largest language is Rust (100% of code files)."],
      places: [BRIEFING_APP, BRIEFING_CORE],
      missing: null,
    },
    {
      kind: "frontDoor",
      quote: null,
      lines: ["The program app starts in app/src/main.rs."],
      places: [BRIEFING_MAIN],
      missing: null,
    },
    {
      kind: "landmarks",
      quote: null,
      lines: ["core/src/lib.rs: 2 files depend on it.", "core/src/store.rs: 2 files depend on it."],
      places: [BRIEFING_LIB, BRIEFING_STORE],
      missing: null,
    },
    {
      kind: "outsideWorld",
      quote: null,
      lines: ["2 outside packages are declared: alpha-io and beta-json."],
      places: [BRIEFING_APP],
      missing: null,
    },
    {
      kind: "whereTheActionIs",
      quote: null,
      lines: [],
      places: [],
      missing: "No git history is stored; index with history to see it.",
    },
    {
      kind: "watchOut",
      quote: null,
      lines: ["The largest cycle has 2 files, in core."],
      places: [BRIEFING_STORE, BRIEFING_PARSE],
      missing: null,
    },
    {
      kind: "bigPicture",
      quote: null,
      lines: [],
      places: [BRIEFING_DOCS],
      missing: null,
    },
    {
      kind: "boundaries",
      quote: null,
      lines: ["Nothing in core depends on app, while 2 files of app depend on core."],
      places: [BRIEFING_CORE, BRIEFING_APP],
      missing: null,
    },
  ],
  purposes: [
    { unit: BRIEFING_APP, text: "The command-line front end.", quoted: true },
    { unit: BRIEFING_CORE, text: "A Rust library of 4 files.", quoted: false },
  ],
  bigPicture: [{ kind: "docsFolder", place: BRIEFING_DOCS }],
  tour: [
    {
      kind: "city",
      camera: [],
      focus: [BRIEFING_APP, BRIEFING_CORE],
      lines: ["2 districts: app and core."],
      handoffs: [{ feature: "map" }],
      missing: null,
    },
    {
      kind: "frontDoor",
      camera: [BRIEFING_MAIN],
      focus: [BRIEFING_MAIN],
      lines: ["The program app starts here, in app/src/main.rs."],
      handoffs: [{ feature: "code", node: BRIEFING_MAIN }],
      missing: null,
    },
    {
      kind: "onePathThrough",
      camera: [BRIEFING_MAIN],
      focus: [BRIEFING_MAIN, BRIEFING_CLI, BRIEFING_LIB],
      lines: ["app/src/main.rs depends directly on 2 files, in 2 parts of the repository."],
      handoffs: [{ feature: "readingOrder", from: BRIEFING_MAIN }],
      missing: null,
    },
    {
      kind: "heart",
      camera: [BRIEFING_LIB],
      focus: [BRIEFING_LIB],
      lines: ["2 files depend on core/src/lib.rs, directly or through others."],
      handoffs: [{ feature: "blastRadius", node: BRIEFING_LIB }],
      missing: null,
    },
    {
      kind: "outsideWorld",
      camera: [BRIEFING_APP],
      focus: [BRIEFING_APP],
      lines: ["2 outside packages are declared: alpha-io and beta-json."],
      handoffs: [{ feature: "search", query: "alpha-io" }],
      missing: null,
    },
    {
      kind: "whereNext",
      camera: [],
      focus: [],
      lines: ["Find something, read from the front door, or explore."],
      handoffs: [{ feature: "search", query: null }, { feature: "readingOrder", from: BRIEFING_MAIN }, { feature: "learningMode" }],
      missing: null,
    },
  ],
  missing: ["No git history is stored; index with history to see it."],
};

/**
 * The same repository before its connections are found: the rows and stops
 * that need them say so (SDD 11.1 "say what is missing"). Stops that do not
 * need them stay.
 */
const NO_LINKS = "Connections are not found yet, so this is not shown.";
export const MOCK_BRIEFING_NO_LINKS: Briefing = {
  ...MOCK_BRIEFING,
  rows: MOCK_BRIEFING.rows.map((r) =>
    r.kind === "landmarks" || r.kind === "watchOut" || r.kind === "boundaries"
      ? { ...r, lines: [], places: [], missing: NO_LINKS }
      : r,
  ),
  tour: MOCK_BRIEFING.tour
    .filter((s) => s.kind !== "onePathThrough" && s.kind !== "heart")
    .map((s) => ({ ...s, handoffs: s.handoffs.filter((h) => h.feature !== "blastRadius" && h.feature !== "readingOrder") })),
  missing: [NO_LINKS, ...MOCK_BRIEFING.missing],
};

/** A repository with no files: nothing to say and no stops, so no tour is offered. */
export const MOCK_BRIEFING_EMPTY: Briefing = {
  short: ["whatThisIs", "parts", "frontDoor"],
  rows: [
    { kind: "whatThisIs", quote: null, lines: [], places: [], missing: "There is no README or description." },
    { kind: "parts", quote: null, lines: ["0 files."], places: [], missing: null },
    { kind: "frontDoor", quote: null, lines: [], places: [], missing: "No program entry point was found." },
  ],
  purposes: [],
  bigPicture: [],
  tour: [],
  missing: [],
};

/** What a scenario says about the first open: never seen, or already seen. */
export const FIRST_OPEN_UNSEEN: FirstOpen = { firstViewDone: false, tour: "notStarted", stop: 0 };
export const FIRST_OPEN_SEEN: FirstOpen = { firstViewDone: true, tour: "skipped", stop: 0 };

export function createMockBriefing(
  briefing: () => Briefing | undefined,
  firstOpen: FirstOpen | undefined,
  hasRepo: () => boolean,
): BriefingApi {
  let seen: FirstOpen = structuredClone(firstOpen ?? FIRST_OPEN_SEEN);
  const requireRepo = () => {
    if (!hasRepo()) throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
  };
  return {
    async getBriefing() {
      requireRepo();
      const b = briefing();
      if (!b) throw new ApiFailure({ code: "notFound", message: "mock: this scenario has no briefing" });
      return structuredClone(b);
    },
    async getFirstOpen() {
      requireRepo();
      return structuredClone(seen);
    },
    async setFirstOpen(next) {
      requireRepo();
      seen = structuredClone(next);
      // What a test reads back.
      (globalThis as { __atlasFirstOpen?: FirstOpen }).__atlasFirstOpen = structuredClone(next);
    },
  };
}
