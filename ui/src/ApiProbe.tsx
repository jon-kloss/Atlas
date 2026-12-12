// Shows the mirrored state read from the store. Rendered only in a plain
// browser with `?mock=...` (see App.tsx), as the proof that the page runs
// against the mock backend; real panels arrive from #127.

import { useConnection, useLens, useRepo, useSeq } from "./state/selectors";

export function ApiProbe() {
  const connection = useConnection();
  const seq = useSeq();
  const lens = useLens();
  const repo = useRepo();
  return (
    <p data-testid="api-probe">
      {connection === "live"
        ? `seq ${seq}, lens ${lens}, ${repo ? `repository ${repo.name}` : "no repository"}`
        : connection}
    </p>
  );
}
