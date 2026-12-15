// The feature introductions (#368, decisions 0039 and 0040): one entry per
// feature, shown once, the first time the user reaches its control or the
// state it explains. To add an introduction for a new feature, add one
// entry to INTROS (and its text to the feature's string file):
//
//   { id: "tool.foo", title: "Foo", lines: [foo.firstContact], trigger: touch('[data-tool="foo"]') }
//
// Triggers (see `Trigger`): `touch` when the user presses or focuses a
// control, `appear` when an element shows up after the user has acted, and
// `state` when the shared state reaches a value. Entries earlier in the
// list win when one action reaches two of them. Pure data: no React.

import type { Snapshot } from "../api/bindings.ts";
import {
  connectionsStrings,
  highways,
  lensIntro,
  statusStrings,
  tools as toolsStrings,
} from "../strings.ts";
import { cyclesTool, unusedTool } from "../strings/cycles.ts";
import { pathTool } from "../strings/path.ts";
import { introStrings as s } from "../strings/intro.ts";

export type Trigger =
  /** The user presses, focuses or changes something inside an element matching `selector`. */
  | { kind: "touch"; selector: string }
  /** An element matching `selector` is on the page (checked once the user has acted). */
  | { kind: "appear"; selector: string }
  /** The shared state satisfies `when` (checked once the user has acted). */
  | { kind: "state"; when: (snapshot: Snapshot) => boolean };

export interface IntroDef {
  /** Stable, lower case: kept in the user's cache folder, so never rename one. */
  id: string;
  title: string;
  /** What it is for and how to use it, then the question about this repository it answers. */
  lines: readonly string[];
  trigger: Trigger;
}

export const touch = (selector: string): Trigger => ({ kind: "touch", selector });
export const appear = (selector: string): Trigger => ({ kind: "appear", selector });
export const when = (test: (snapshot: Snapshot) => boolean): Trigger => ({ kind: "state", when: test });

const lens = (id: string) => touch(`input[name="lens"][value="${id}"]`);
const tab = (id: string) => touch(`.inspector-tab[id$="-tab-${id}"]`);

/** Highways are drawn once the connections are found and the view is a district or module view. */
const highwaysVisible = (snap: Snapshot): boolean =>
  snap.links.phase === "ready" && (snap.location.level === "systems" || snap.location.level === "modules");

export const INTROS: readonly IntroDef[] = [
  // Lenses and the legend (#444). The Lenses panel carries its own hint.
  { id: "lens.structure", title: s.title.lensStructure, lines: [lensIntro.structure], trigger: lens("structure") },
  { id: "lens.size", title: s.title.lensSize, lines: s.lensSize, trigger: lens("size") },
  { id: "lens.dependencies", title: s.title.lensDependencies, lines: [lensIntro.dependencies], trigger: lens("dependencies") },
  { id: "lens.cycles", title: s.title.lensCycles, lines: [lensIntro.cycles], trigger: lens("cycles") },
  { id: "lens.unused", title: s.title.lensUnused, lines: [lensIntro.unused], trigger: lens("unused") },
  { id: "legend", title: s.title.legend, lines: s.legend, trigger: touch(".legend") },

  // The inspector and its tabs: a tab's own introduction comes before the general one.
  { id: "tab.code", title: s.title.codeTab, lines: s.codeTab, trigger: tab("code") },
  { id: "tab.connections", title: s.title.connectionsTab, lines: [connectionsStrings.intro], trigger: tab("connections") },
  { id: "inspector", title: s.title.inspector, lines: s.inspector, trigger: when((snap) => snap.selection != null) },

  // Moving about.
  { id: "minimap", title: s.title.minimap, lines: s.minimap, trigger: touch('[data-testid="minimap"]') },
  { id: "breadcrumb", title: s.title.breadcrumb, lines: s.breadcrumb, trigger: touch(".identity-crumbs, .identity-ladder") },
  { id: "search", title: s.title.search, lines: s.search, trigger: touch('[data-testid="search"]') },
  { id: "mode.2d", title: s.title.mode2d, lines: s.mode2d, trigger: when((snap) => snap.mode === "2d") },

  // The Tools panel (#449, #509, #510) and export (#475). The panel's own hint is on screen.
  { id: "tool.blast", title: s.title.blastRadius, lines: [toolsStrings.intro], trigger: appear(".tool-blast") },
  { id: "tool.path", title: s.title.pathBetween, lines: [pathTool.howTo], trigger: appear(".tool-path") },
  { id: "tool.cycles", title: s.title.cycles, lines: [cyclesTool.firstContact], trigger: appear(".tool-cycles") },
  { id: "tool.unused", title: s.title.unused, lines: [unusedTool.firstContact], trigger: appear(".tool-unused") },
  { id: "export", title: s.title.export, lines: s.export, trigger: appear(".export") },

  // Status area and the map itself.
  { id: "scip", title: s.title.scip, lines: [statusStrings.scipIntro], trigger: appear('[data-testid="status-scip"]') },
  { id: "highways", title: s.title.highways, lines: [highways.intro, highways.howTo, highways.question], trigger: when(highwaysVisible) },
];

export const INTRO_IDS: readonly string[] = INTROS.map((d) => d.id);
