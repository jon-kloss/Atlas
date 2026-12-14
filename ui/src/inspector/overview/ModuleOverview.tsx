// The Overview tab of a module (#139): totals over every file below it, its
// child modules as links, and its files ranked by the active lens.

import type { ModuleOverview as ModuleData } from "../../api/client.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { formatCount, formatCountText } from "../overview.ts";
import { ChildLinks } from "./ChildLinks.tsx";
import { EdgeRows } from "./EdgeRows.tsx";
import { useConnections } from "./useConnections.ts";
import { RankedFiles } from "./RankedFiles.tsx";

export function ModuleOverview({ data, onShowAll }: { data: ModuleData; onShowAll?: () => void }) {
  const connections = useConnections(data.node);
  return (
    <div className="overview">
      <dl className="overview-facts" aria-label={t.metricsLabel}>
        <dt>{t.rowFiles}</dt>
        <dd>{formatCount(data.files)}</dd>
        <dt>{t.rowLinesTotal}</dt>
        <dd>{formatCountText(data.lines)}</dd>
      </dl>
      {data.childModules.length > 0 && (
        <ChildLinks
          title={t.childModulesTitle(formatCount(data.childModulesTotal))}
          label={t.childModulesLabel}
          nodes={data.childModules}
          total={data.childModulesTotal}
        />
      )}
      <EdgeRows section="out" title={t.connectionsOutTitle} state={connections} onShowAll={onShowAll} />
      <EdgeRows section="in" title={t.connectionsInTitle} state={connections} onShowAll={onShowAll} />
      <RankedFiles container={data.node.id} title={t.rankedTitleModule} />
    </div>
  );
}
