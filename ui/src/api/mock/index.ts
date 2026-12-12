// The mock backend: answers the commands in memory from fixture.ts. Used in a
// plain browser (`?mock=<scenario>`) and in tests; never inside the shell.

import { ApiFailure, type ApiBackend } from "../backend.ts";
import { scenarios, type Scenario } from "./fixture.ts";

export { scenarios };

export function createMockBackend(
  name: string | Scenario = "small",
  /** How the script is delivered; the default is a macrotask per envelope. */
  schedule: (run: () => void) => void = (run) => void setTimeout(run, 0),
): ApiBackend {
  const scenario = typeof name === "string" ? (scenarios[name] ?? scenarios.small) : name;
  const noRepository = () =>
    new ApiFailure({ code: "noRepository", message: "mock: no repository is open" });
  return {
    async getSnapshot() {
      if (scenario.snapshot === null) throw noRepository();
      return { ...scenario.snapshot };
    },
    async subscribe(onEnvelope) {
      if (scenario.snapshot === null) throw noRepository();
      for (const envelope of scenario.script) {
        schedule(() => onEnvelope(structuredClone(envelope)));
      }
      return { ...scenario.snapshot };
    },
  };
}
