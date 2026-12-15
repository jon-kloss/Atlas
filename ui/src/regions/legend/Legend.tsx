// The basic legend (#135, SDD 9 "Legend: always on screen"): the active
// lens, what colour and height mean, and the colour scale with real units.
// Nothing is told by colour alone: every category chip carries its name.
// The lens words come from Rust as it words them. While a set is lit
// (#348) a first line says what is lit and what is dimmed. A lens whose
// values come from the connections (#444) says when they are missing or
// from before the last change (`Snapshot.links`). A Git lens (#558) says
// when there is no history, while it is read, and how far back a shallow
// clone goes.

import type { ReactNode } from "react";
import { api, type GitState, type Highlight, type History, type LensInfo, type LensScale, type Links } from "../../api/client";
import { categoryColour } from "../../theme";
import {
  useFocusLinks,
  useHighlight,
  useHistory,
  useLens,
  useLinks,
  useRepo,
  useSelection,
} from "../../state/selectors";
import { noteLit } from "../../state/litSet";
import * as text from "../../strings";
import { useLensInfos } from "../lensInfo";
import { FocusLine } from "./FocusLine";
import { ShapeKey } from "./ShapeKey";
import { historyNote } from "./historyNote";

/** Category chips shown before "and N more". */
export const MAX_CHIPS = 8;

const number = new Intl.NumberFormat("en-US");

function ScaleView({ scale, lens, showCounts }: { scale: LensScale; lens: LensInfo; showCounts: boolean }) {
  switch (scale.kind) {
    case "none":
      return <p className="quiet legend-note">{text.legend.noValues}</p>;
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

/**
 * What the legend says about a lens's connections (#444): `null` when its
 * values do not come from them or are current.
 */
export function connectionsNote(lens: LensInfo, links: Links | undefined): string | null {
  // No values at all yet: the legend already says colours come with the index.
  if (!lens.usesConnections || links == null || lens.scale.kind === "none") return null;
  switch (links.phase) {
    case "off":
      return text.legend.connectionsOff;
    case "resolving":
      return text.legend.connectionsResolving;
    case "ready":
    case "updating":
      return links.measuresCurrent ? null : text.legend.connectionsStale;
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
  // Clear means clear: no writer puts a kept set back afterwards (#609).
  noteLit(null);
  api.clearHighlight().catch((e: unknown) => {
    console.error("atlas: could not clear the highlight", e);
  });
}

/** Size's height is its colour measure: the colour range already says it. */
function sameAsColour(lens: LensInfo): boolean {
  const h = lens.heightRange;
  const s = lens.scale;
  return h != null && s.kind === "sequential" && s.min === h.min && s.max === h.max && s.unit === h.unit;
}

/** The legend of `lens` (null while the descriptions load). Pure: the tests draw it directly. */
export function LegendView({
  lens,
  active,
  highlight = null,
  links,
  history,
  git = null,
  onClearHighlight = clearHighlight,
  focus = null,
}: {
  lens: LensInfo | undefined;
  active: string;
  highlight?: Highlight | null;
  /** The connections' state; without it no connection note is shown. */
  links?: Links;
  /** The git history's state (#558); without it no history note is shown. */
  history?: History;
  git?: GitState | null;
  onClearHighlight?: () => void;
  /** A focus lit (#536) takes the first line's place. */
  focus?: ReactNode;
}) {
  const connections = lens ? connectionsNote(lens, links) : null;
  // Counts and ranges from missing connections would be zeros dressed as facts (#564).
  const measured = lens == null || links == null || !lens.usesConnections || (links.phase !== "off" && links.phase !== "resolving");
  const historyLine = lens ? historyNote(lens, history, git) : null;
  return (
    <div className="legend" aria-label={text.legend.label} role="group">
      {/* A focus lit (#536) says what it lights itself; the set's live region stays, empty. */}
      <HighlightLine highlight={focus ? null : highlight} onClear={onClearHighlight} />
      {focus}
      {lens ? (
        <>
          <p className="legend-title">
            <span className="quiet">{text.legend.lens}: </span>
            <strong>{lens.name}</strong>
          </p>
          <p className="legend-means">{lens.colourMeans}</p>
          <p className="legend-means">
            {lens.heightMeans}
            {lens.heightRange != null && measured && !sameAsColour(lens) && (
              <>
                {" "}
                <span className="quiet" data-testid="legend-height-range">
                  {text.legend.heightRange(
                    lens.heightRange.min == null ? "?" : number.format(lens.heightRange.min),
                    lens.heightRange.max == null ? "?" : number.format(lens.heightRange.max),
                    lens.heightRange.unit,
                  )}
                </span>
              </>
            )}
          </p>
          {lens.note != null && <p className="quiet legend-note">{lens.note}</p>}
          {connections != null && (
            <p className="quiet legend-note" data-testid="legend-connections">
              {connections}
            </p>
          )}
          {historyLine != null && (
            <p className="quiet legend-note" data-testid="legend-history">
              {historyLine}
            </p>
          )}
          {/* Counts that come from missing connections would be zeros dressed as facts (#564). */}
          <ScaleView scale={lens.scale} lens={lens} showCounts={measured} />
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
  const links = useLinks();
  const history = useHistory();
  const git = useRepo()?.git ?? null;
  const focusLinks = useFocusLinks();
  const selection = useSelection();
  const { lenses } = useLensInfos();
  const focus = focusLinks.lit ? <FocusLine focus={focusLinks} selection={selection} /> : null;
  return (
    <LegendView
      lens={lenses.find((l) => l.id === active)}
      active={active}
      highlight={highlight}
      links={links}
      history={history}
      git={git}
      focus={focus}
    />
  );
}
