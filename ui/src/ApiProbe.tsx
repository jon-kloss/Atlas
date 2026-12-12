// Shows the snapshot `seq` read through `api`. Rendered only in a plain
// browser with `?mock=...` (see App.tsx), as the proof that the page can run
// against the mock backend. Replaced by real components from #124.

import { useEffect, useState } from "react";
import { api } from "./api/client";

export function ApiProbe() {
  const [text, setText] = useState("loading");
  useEffect(() => {
    let live = true;
    api.getSnapshot().then(
      (snapshot) => live && setText(`snapshot seq ${snapshot.seq}`),
      (error: unknown) => live && setText(error instanceof Error ? error.message : "error"),
    );
    return () => {
      live = false;
    };
  }, []);
  return <p data-testid="api-probe">{text}</p>;
}
