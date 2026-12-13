// The Overview tab of a district (#139): counts, languages with their shares
// in text, and the top 20 files for the active lens. Summary, archetype,
// entry points, bridges and owners belong to later milestones and are absent.

import type { UnitOverview as UnitData } from "../../api/client.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { formatCount, formatCountText } from "../overview.ts";
import { Languages } from "./Languages.tsx";
import { RankedFiles } from "./RankedFiles.tsx";

/** How many top files a district lists (SDD 17.1). */
export const TOP_FILES = 20;

export function UnitOverview({ data }: { data: UnitData }) {
  return (
    <div className="overview">
      <dl className="overview-facts" aria-label={t.metricsLabel}>
        <dt>{t.rowFiles}</dt>
        <dd>{formatCount(data.files)}</dd>
        <dt>{t.rowLinesTotal}</dt>
        <dd>{formatCountText(data.lines)}</dd>
        <dt>{t.rowModules}</dt>
        <dd>{formatCount(data.modules)}</dd>
      </dl>
      <Languages languages={data.languages} totalLines={data.lines} />
      <RankedFiles container={data.node.id} limit={TOP_FILES} title={t.rankedTitleUnit} />
    </div>
  );
}
