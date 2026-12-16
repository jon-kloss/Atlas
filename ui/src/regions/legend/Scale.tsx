// The colour scale of a lens, one view per scale kind (#560, SDD 9): a
// sequential or two-hue bar with its real range and unit, named classes with
// counts, or unit chips. Nothing is told by colour alone.

import type { IndexPhase } from "../../api/bindings.ts";
import type { LensInfo, LensScale } from "../../api/client";
import { categoryColour } from "../../theme";
import * as text from "../../strings";
import { legendNoValuesStrings } from "../../strings/wording.ts";

/** Category chips shown before "and N more". */
export const MAX_CHIPS = 8;

const number = new Intl.NumberFormat("en-US");

/** Why there are no colours, by the state of the index (#542). */
function noValuesText(phase: IndexPhase): string {
  if (phase === "noRepo") return legendNoValuesStrings.noRepo;
  if (phase === "error") return legendNoValuesStrings.error;
  return legendNoValuesStrings.indexing;
}

export function ScaleView({
  scale,
  lens,
  showCounts = true,
  phase = "ready",
}: {
  scale: LensScale;
  lens: LensInfo;
  /** False while the connections are missing: counts would be zeros dressed as facts (#564). */
  showCounts?: boolean;
  /** The index state: it says why there are no colours (#542). */
  phase?: IndexPhase;
}) {
  switch (scale.kind) {
    case "none":
      return <p className="quiet legend-note">{noValuesText(phase)}</p>;
    case "sequential":
    case "twoHue": {
      const range = text.legend.range(
        scale.min == null ? "?" : number.format(scale.min),
        scale.max == null ? "?" : number.format(scale.max),
        scale.unit,
      );
      const two = scale.kind === "twoHue";
      return (
        <div className="legend-scale">
          <div
            className={`legend-bar${two ? " is-two-hue" : ""}`}
            role="img"
            aria-label={two ? text.legend.twoHueLabel(scale.unit) : text.legend.barLabel(scale.unit)}
          />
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
    case "classes":
      // Every class carries its name and count: never colour alone.
      return (
        <ul className="legend-chips legend-classes" aria-label={text.legend.classList} data-lens={lens.id}>
          {scale.classes.map((c) => (
            <li key={c.name} className="legend-chip">
              <span
                className="legend-swatch"
                style={{ background: c.colour ?? "var(--ramp-low)" }}
                aria-hidden="true"
              />
              <span className="legend-chip-name">{c.name}</span>
              {showCounts && <span className="quiet">{text.legend.classFiles(number.format(c.files), c.files)}</span>}
            </li>
          ))}
        </ul>
      );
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
