// The basic legend (#135, SDD 9 "Legend: always on screen"): the active
// lens, what colour and height mean, and the colour scale with real units.
// Nothing is told by colour alone: every category chip carries its name.
// The words come from Rust as it words them; the legend adds none.

import type { LensInfo, LensScale } from "../../api/client";
import { categoryColour } from "../../theme";
import { useLens } from "../../state/selectors";
import * as text from "../../strings";
import { useLensInfos } from "../lensInfo";
import { ShapeKey } from "./ShapeKey";

/** Category chips shown before "and N more". */
export const MAX_CHIPS = 8;

const number = new Intl.NumberFormat("en-US");

function ScaleView({ scale, lens }: { scale: LensScale; lens: LensInfo }) {
  switch (scale.kind) {
    case "none":
      return <p className="quiet legend-note">{text.legend.noValues}</p>;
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

/** The legend of `lens` (null while the descriptions load). Pure: the tests draw it directly. */
export function LegendView({ lens, active }: { lens: LensInfo | undefined; active: string }) {
  return (
    <div className="legend" aria-label={text.legend.label} role="group">
      {lens ? (
        <>
          <p className="legend-title">
            <span className="quiet">{text.legend.lens}: </span>
            <strong>{lens.name}</strong>
          </p>
          <p className="legend-means">{lens.colourMeans}</p>
          <p className="legend-means">{lens.heightMeans}</p>
          {lens.note != null && <p className="quiet legend-note">{lens.note}</p>}
          <ScaleView scale={lens.scale} lens={lens} />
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
  const { lenses } = useLensInfos();
  return <LegendView lens={lenses.find((l) => l.id === active)} active={active} />;
}
