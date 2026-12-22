import { api, type LensInfo } from "../api/client";
import { ScaleView } from "../regions/legend/Scale";
import { LegendView } from "../regions/legend/Legend";
import { blockMap as text } from "../strings/blockMap";
import { blocks } from "../strings/blocks";
import { MAX_RIBBONS } from "./scenePlan";
import {
  useFocusLinks, useHighlight, useHistory, useIndex, useLens, useLinks, useRepo, useTimeWindow,
} from "../state/selectors";
import "./blockLegend.css";

export function BlockLegend({ info, files, failed, busy, filtered }: {
  info?: LensInfo;
  files?: { incoming: Set<string>; outgoing: Set<string> };
  failed: boolean;
  busy: boolean;
  filtered?: boolean;
}) {
  const active = useLens();
  const phase = useIndex().phase;
  const history = useHistory();
  const links = useLinks();
  const focus = useFocusLinks();
  const highlight = useHighlight();
  const git = useRepo()?.git;
  const timeWindow = useTimeWindow();
  return (
    <div className="bw-legend">
      <details>
        <summary aria-label={text.legend}>
          <strong>{info?.name ?? active}</strong>
          {busy && <small role="status">{text.resetting}</small>}
          {failed && <small role="status">{text.missing}</small>}
          {files && (
            <span className="bw-directions">
              <span>{text.incoming} {files.incoming.size}</span>
              <span>{text.outgoing} {files.outgoing.size}</span>
            </span>
          )}
        </summary>
        {filtered && <p className="bw-shortcuts">{blocks.scaleScope}</p>}
        <LegendView
          lens={info}
          active={active}
          phase={phase}
          highlight={focus.lit ? null : highlight}
          links={links}
          history={history}
          git={git}
          showShapes={false}
          timeWindow={info?.history === "window" ? {
            value: timeWindow,
            onChange: (value) => void api.setTimeWindow(value),
          } : null}
          focus={files && (
            <>
              <label>
                <input
                  type="checkbox"
                  checked={focus.includePossible}
                  onChange={(e) => void api.setFocusPossible(e.currentTarget.checked)}
                />{" "}{text.possible}
              </label>
              {files.incoming.size + files.outgoing.size > MAX_RIBBONS && <p>{text.limited(MAX_RIBBONS)}</p>}
            </>
          )}
        />
        <p className="bw-shortcuts">{text.confidence}</p>
        <p className="bw-shortcuts">{text.keyboard}</p>
      </details>
      {info && (
        <div className="bw-scale">
          <p>{info.heightMeans}</p>
          <ScaleView scale={info.scale} lens={info} phase={phase}
            showCounts={!filtered && (!info.usesConnections || links.measuresCurrent)} />
        </div>
      )}
    </div>
  );
}
