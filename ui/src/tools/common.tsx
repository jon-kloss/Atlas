// Small parts shared by the Cycles and Unused tools (#509).

import { api } from "../api/client";
import { ApiFailure } from "../api/backend";
import type { LinksPhase } from "../api/bindings";

export const number = new Intl.NumberFormat("en-US");

export function failureText(e: unknown, noRepository: string, failed: string): string {
  return e instanceof ApiFailure && e.error.code === "noRepository" ? noRepository : failed;
}

export function fly(node: string) {
  void api.flyTo({ node }).catch((e: unknown) => {
    console.warn("atlas: could not fly to the node", e);
  });
}

/** "Not found yet" beside a list the tool is showing would contradict it: show it only without one. */
export function notePhase(phase: LinksPhase, listed: boolean): LinksPhase {
  return listed && (phase === "off" || phase === "resolving") ? "ready" : phase;
}

/** The note that says the connections are not ready or are being updated. */
export function LinksNote({ phase, off, updating, testId }: { phase: LinksPhase; off: string; updating: string; testId: string }) {
  if (phase === "off" || phase === "resolving") {
    return (
      <p className="quiet tool-note" data-testid={testId}>
        {off}
      </p>
    );
  }
  if (phase === "updating") {
    return (
      <p className="quiet tool-note" data-testid={testId}>
        {updating}
      </p>
    );
  }
  return null;
}
