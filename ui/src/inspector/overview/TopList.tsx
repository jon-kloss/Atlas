// The top list (#560, SDD 9): the 20 highest-ranked files for the active lens
// over the whole repository. It sits under the briefing's facts; a row flies
// to its building. The ranking is Rust's (`list_ranked_files` with no
// container), so the same rows a module shows are used here.

import { useLens } from "../../state/selectors.ts";
import { inspectorStrings as inspector } from "../../strings.ts";
import { topList as t } from "../../strings/legend-top.ts";
import { RankedFiles } from "./RankedFiles.tsx";

export const TOP_LIST_ROWS = 20;

export function TopList() {
  const lens = useLens();
  return (
    <RankedFiles
      container={null}
      limit={TOP_LIST_ROWS}
      title={() => t.title(TOP_LIST_ROWS, inspector.lensName[lens])}
    />
  );
}
