// Shows the mirrored state read from the store. Rendered only in a plain
// browser with `?mock=...` (see App.tsx), as the proof that the page runs
// against the mock backend; real panels arrive from #127.

import type { CSSProperties } from "react";
import { useConnection, useLens, useRepo, useSeq } from "./state/selectors";

// Read by tests and screen readers, never seen: fixed, so it adds no height to
// the page, and clipped in every theme (#533).
const HIDDEN: CSSProperties = {
  position: "fixed",
  top: 0,
  left: 0,
  width: 1,
  height: 1,
  margin: 0,
  padding: 0,
  overflow: "hidden",
  clipPath: "inset(50%)",
  whiteSpace: "nowrap",
  pointerEvents: "none",
};

export function ApiProbe() {
  const connection = useConnection();
  const seq = useSeq();
  const lens = useLens();
  const repo = useRepo();
  return (
    <p data-testid="api-probe" style={HIDDEN}>
      {connection === "live"
        ? `seq ${seq}, lens ${lens}, ${repo ? `repository ${repo.name}` : "no repository"}`
        : connection}
    </p>
  );
}
