// The Overview tab of a region (#139): counts, the districts inside it as
// links, and its languages.

import type { RegionOverview as RegionData } from "../../api/client.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { formatCount, formatCountText } from "../overview.ts";
import { ChildLinks } from "./ChildLinks.tsx";
import { Languages } from "./Languages.tsx";

export function RegionOverview({ data }: { data: RegionData }) {
  return (
    <div className="overview">
      <dl className="overview-facts" aria-label={t.metricsLabel}>
        <dt>{t.rowUnits}</dt>
        <dd>{formatCount(data.unitsTotal)}</dd>
        <dt>{t.rowFiles}</dt>
        <dd>{formatCount(data.files)}</dd>
        <dt>{t.rowLinesTotal}</dt>
        <dd>{formatCountText(data.lines)}</dd>
      </dl>
      {data.units.length > 0 && (
        <ChildLinks
          title={t.childUnitsTitle(formatCount(data.unitsTotal))}
          label={t.childUnitsLabel}
          nodes={data.units}
          total={data.unitsTotal}
        />
      )}
      <Languages languages={data.languages} totalLines={data.lines} />
    </div>
  );
}
