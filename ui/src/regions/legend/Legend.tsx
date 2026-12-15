// The basic legend (#135, SDD 9 "Legend: always on screen"): the active
// lens, what colour and height mean, and the colour scale with real units.
// Nothing is told by colour alone: every category chip carries its name.
// The lens words come from Rust as it words them. While a set is lit
// (#348) a first line says what is lit and what is dimmed.

import { api, type Highlight, type LensInfo, type LensScale } from "../../api/client";
import type { IndexPhase } from "../../api/bindings.ts";
import { categoryColour } from "../../theme";
import { useHighlight, useIndex, useLens } from "../../state/selectors";
import * as text from "../../strings";
import { legendNoValuesStrings } from "../../strings/wording.ts";
import { useLensInfos } from "../lensInfo";
import { ShapeKey } from "./ShapeKey";

/** Category chips shown before "and N more". */
export const MAX_CHIPS = 8;

const number = new Intl.NumberFormat("en-US");

function noValuesText(phase: IndexPhase): string {
  if (phase === "noRepo") return legendNoValuesStrings.noRepo;
  if (phase === "error") return legendNoValuesStrings.error;
  return text.legend.noValues;
}

function ScaleView({ scale, lens, phase }: { scale: LensScale; lens: LensInfo; phase: IndexPhase }) {
  switch (scale.kind) {
    case "none":
      return <p className="quiet legend-note">{noValuesText(phase)}</p>;
    case "sequential": {
      const range = text.legend.range(
        scale.min == null ? "?" : number.format(scale.min),
        scale.max == null ? "?" : number.format(scale.max),
        scale.unit,
      );
      return (
        <div className="legend-scale">
          <div className="legend-bar" role="img" aria-label={text.legend.barLabel(scale.unit)} />
          <div className="legend-bar-ends quiet" aria-hidden="true">
            <span>{text.legend.scaleLow}</span>
            <span>{text.legend.scaleHigh}</span>
          </div>
          <p className="legend-range" data-testid="legend-range">
            {range}
          </p>
        </div>
      );
    }
    case "categorical": {
      const shown = scale.entries.slice(0, MAX_CHIPS);
      const more = scale.entries.length - shown.length + scale.more;
      return (
        <ul className="legend-chips" aria-label={text.legend.unitList} data-lens={lens.id}>
          {shown.map((entry, i) => (
            <li key={i} className="legend-chip">
              <span
                className="legend-swatch"
                style={{ background: categoryColour(i).colour }}
                aria-hidden="true"
              />
              {/* Repository text: inserted as text, never as markup. */}
              <span className="legend-chip-name">{entry.name}</span>
            </li>
          ))}
          {more > 0 && <li className="legend-more quiet">{text.legend.more(more)}</li>}
        </ul>
      );
    }
  }
}

/** "Lit: 12 files in 3 districts, 1 not on the map. Dimmed: everything else." */
export function highlightSummary(h: Highlight): string {
  const lit = text.highlight.lit(number.format(h.lit), h.lit, number.format(h.districts), h.districts);
  const missing = h.notOnMap > 0 ? `, ${text.highlight.notOnMap(number.format(h.notOnMap))}` : "";
  return `${lit}${missing}. ${text.highlight.dimmed}.`;
}

/**
 * The first line while a set is lit (#348): what is lit, what is dimmed, and
 * Clear. The text sits in a polite live region that is always present, so
 * its appearing and each change are announced.
 */
function HighlightLine({ highlight, onClear }: { highlight: Highlight | null; onClear: () => void }) {
  return (
    <div className="legend-highlight" data-active={highlight ? "true" : "false"} data-testid="legend-highlight">
      <p className="legend-highlight-text" aria-live="polite" aria-atomic="true">
        {highlight && (
          <>
            {/* Repository text: inserted as text, never as markup. */}
            {highlight.label !== "" && (
              <>
                <strong className="legend-highlight-label">{highlight.label}</strong>
                {". "}
              </>
            )}
            <span>{highlightSummary(highlight)}</span>
          </>
        )}
      </p>
      {highlight && (
        <button type="button" className="legend-clear" aria-label={text.highlight.clearLabel} onClick={onClear}>
          {text.highlight.clear}
        </button>
      )}
    </div>
  );
}

function clearHighlight() {
  api.clearHighlight().catch((e: unknown) => {
    console.error("atlas: could not clear the highlight", e);
  });
}

/** The legend of `lens` (null while the descriptions load). Pure: the tests draw it directly. */
export function LegendView({
  lens,
  active,
  highlight = null,
  phase = "ready",
  onClearHighlight = clearHighlight,
}: {
  lens: LensInfo | undefined;
  active: string;
  highlight?: Highlight | null;
  /** The index state: it says why there are no colours. */
  phase?: IndexPhase;
  onClearHighlight?: () => void;
}) {
  return (
    <div className="legend" aria-label={text.legend.label} role="group">
      <HighlightLine highlight={highlight} onClear={onClearHighlight} />
      {lens ? (
        <>
          <p className="legend-title">
            <span className="quiet">{text.legend.lens}: </span>
            <strong>{lens.name}</strong>
          </p>
          <p className="legend-means">{lens.colourMeans}</p>
          <p className="legend-means">{lens.heightMeans}</p>
          {lens.note != null && <p className="quiet legend-note">{lens.note}</p>}
          <ScaleView scale={lens.scale} lens={lens} phase={phase} />
        </>
      ) : (
        <p className="legend-title">
          <span className="quiet">{text.legend.lens}: </span>
          <strong>{active}</strong>
        </p>
      )}
      <ShapeKey />
    </div>
  );
}

export function Legend() {
  const active = useLens();
  const highlight = useHighlight();
  const phase = useIndex().phase;
  const { lenses } = useLensInfos();
  return <LegendView lens={lenses.find((l) => l.id === active)} active={active} highlight={highlight} phase={phase} />;
}
