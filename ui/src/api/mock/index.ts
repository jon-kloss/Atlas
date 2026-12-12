// The mock backend: answers the commands in memory from fixture.ts. Used in a
// plain browser (`?mock=<scenario>`) and in tests; never inside the shell.
//
// Like Rust, it keeps one state and one `seq` counter for every subscriber:
// a state command that changes a value sends one event to each, and a
// command that changes nothing sends none.

import type { ApiEvent, Envelope, Snapshot } from "../bindings.ts";
import { ApiFailure, type ApiBackend } from "../backend.ts";
import { applyEvent } from "../../state/reduce.ts";
import { INDEXING, problemNode, problemNodeOf, scenarios, type Scenario } from "./fixture.ts";
import { createMockFiles, type MockFiles } from "./files.ts";

export { scenarios };

export function createMockBackend(
  name: string | Scenario = "small",
  /** How events are delivered; the default is a macrotask per envelope. */
  schedule: (run: () => void) => void = (run) => void setTimeout(run, 0),
): ApiBackend & Pick<MockFiles, "simulateDiskChange"> {
  const scenario = typeof name === "string" ? (scenarios[name] ?? scenarios.small) : name;
  // The state is the scenario's snapshot with its script applied. Until a
  // command changes something, `subscribe` replays the scenario (snapshot,
  // then script) so the client's filtering is exercised; afterwards it
  // returns the current state.
  // As Rust starts with `--theme` (#126), the mock starts with the theme the
  // page was given on `window.__ATLAS_SHELL__`, if any.
  const shellTheme = (globalThis as { __ATLAS_SHELL__?: { theme?: unknown } }).__ATLAS_SHELL__?.theme;
  const start: Snapshot =
    shellTheme === "night" || shellTheme === "blueprint"
      ? { ...scenario.snapshot, theme: shellTheme }
      : scenario.snapshot;
  let state: Snapshot = scenario.script.reduce(applyEvent, start);
  const scriptEnd = Math.max(start.seq, ...scenario.script.map((e) => e.seq));
  let seq = scriptEnd;
  // One backend can serve several stores (webviews); it has no webview
  // labels, so unlike Rust it cannot replace a reloaded webview's stream.
  const subscribers = new Set<(envelope: Envelope) => void>();

  const current = (): Snapshot => state;

  const publish = (event: ApiEvent) => {
    seq += 1;
    const envelope: Envelope = { seq, event };
    state = applyEvent(current(), envelope);
    for (const deliver of subscribers) schedule(() => deliver(structuredClone(envelope)));
  };

  /** Publishes `event` when `field` would change. */
  const change = async <K extends keyof Snapshot>(field: K, value: Snapshot[K], event: ApiEvent) => {
    if (JSON.stringify(current()[field]) !== JSON.stringify(value)) publish(event);
  };

  const files = createMockFiles(
    () => scenario.nodes,
    () => current().repo != null,
    (event) => publish(event),
  );

  return {
    async listParseProblems() {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const count = scenario.problems ?? 0;
      const rows = Array.from({ length: count }, (_, i) => {
        const n = problemNode(i);
        return { id: n.id, kind: n.kind, flags: 1, value: 0, name: n.path ?? n.name };
      });
      return { meta: { total: count, valueUnit: "" }, rows };
    },
    readFile: files.readFile,
    openFile: files.openFile,
    closeFile: files.closeFile,
    statFile: files.statFile,
    saveFile: files.saveFile,
    simulateDiskChange: files.simulateDiskChange,
    async getSnapshot() {
      return structuredClone(current());
    },
    async subscribe(onEnvelope) {
      const now = current();
      subscribers.add(onEnvelope);
      if (seq === scriptEnd) {
        for (const envelope of scenario.script) {
          schedule(() => onEnvelope(structuredClone(envelope)));
        }
        return structuredClone(start);
      }
      // As Rust does: a hello with the snapshot's seq takes the next seq.
      const snapshot = structuredClone(now);
      seq += 1;
      state = { ...state, seq };
      const hello: Envelope = { seq, event: { type: "hello", seq: snapshot.seq } };
      schedule(() => onEnvelope(hello));
      return snapshot;
    },
    async select(id) {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const node = scenario.nodes.find((n) => n.id === id) ?? problemNodeOf(id);
      if (!node) throw new ApiFailure({ code: "notFound", message: `mock: no node ${id}` });
      await change("selection", node, { type: "selectionChanged", selection: node });
    },
    async clearSelection() {
      await change("selection", null, { type: "selectionChanged", selection: null });
    },
    async setLens(lens) {
      await change("lens", lens, { type: "lensChanged", lens });
    },
    async setMode(mode) {
      await change("mode", mode, { type: "modeChanged", mode });
    },
    async setTheme(theme) {
      await change("theme", theme, { type: "themeChanged", theme });
    },
    async setMapInsets(insets) {
      // Unlike Rust, no event: the page sends its insets on every start, and
      // an event would shift the `seq` the scenarios and their specs script
      // (#127). The value is kept, so a test can read it with getSnapshot.
      state = { ...state, insets: { ...insets } };
    },
    // The mock indexes instantly: indexing, then ready.
    async openRepository(path) {
      if (current().repo != null) {
        throw new ApiFailure({ code: "refused", message: "mock: a repository is already open" });
      }
      if (path === "") throw new ApiFailure({ code: "refused", message: "mock: no such folder" });
      const name = path.split(/[\\/]/).filter((p) => p !== "").pop() ?? "repository";
      const repo = { name, branch: null, rootLabel: path, git: "none" as const };
      publish({ type: "repoChanged", repo });
      publish({ type: "indexChanged", index: { ...INDEXING } });
      publish({ type: "indexChanged", index: { ...INDEXING, phase: "ready", stage: null } });
    },
    async rebuildIndex() {
      if (current().repo == null) {
        throw new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
      }
      const files = current().index.done;
      publish({ type: "indexChanged", index: { ...INDEXING } });
      publish({ type: "indexChanged", index: { ...INDEXING, phase: "ready", stage: null, done: files } });
    },
  };
}
