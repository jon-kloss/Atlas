// The legend's first line while a focus is lit (#536, SDD 6.5): what the
// selection lights and what is dimmed, the Possible toggle (SDD 6.2) and
// Clear, which clears the selection (as Esc does). The text sits in a polite
// live region, so each new focus is announced.

import { api, type FocusLinks, type NodeRef } from "../../api/client";
import { focusStrings as text } from "../../strings/focus";

const number = new Intl.NumberFormat("en-US");

/** "Lit: what this uses (3 files) and what uses it (1 file). Dimmed: everything else." */
export function focusSummary(lit: NonNullable<FocusLinks["lit"]>): string {
  const what = text.lit(number.format(lit.uses), lit.uses, number.format(lit.usedBy), lit.usedBy);
  const grouped = lit.grouped ? ` ${text.grouped}.` : "";
  return `${what}. ${text.dimmed}.${grouped}`;
}

function report(what: string) {
  return (e: unknown) => console.warn(`atlas: could not ${what}`, e);
}

export function FocusLine({
  focus,
  selection,
  onPossible = (on) => void api.setFocusPossible(on).catch(report("change the Possible toggle")),
  onClear = () => void api.clearSelection().catch(report("clear the focus")),
}: {
  focus: FocusLinks;
  selection: NodeRef | null;
  onPossible?: (on: boolean) => void;
  onClear?: () => void;
}) {
  const lit = focus.lit;
  if (!lit) return null;
  const standIn = selection?.kind === "symbol" && !lit.symbol;
  return (
    <div className="legend-highlight" data-active="true" data-testid="legend-focus">
      <div className="legend-highlight-text">
        <p className="legend-focus-text" aria-live="polite" aria-atomic="true">
          {/* Repository text: inserted as text, never as markup. */}
          {selection && (
            <>
              <strong className="legend-highlight-label">{selection.name}</strong>
              {". "}
            </>
          )}
          <span>{focusSummary(lit)}</span>
          {standIn && <span className="quiet"> {text.fileGrain}.</span>}
        </p>
        <label className="legend-focus-possible" title={text.possibleHint}>
          <input
            type="checkbox"
            data-testid="legend-focus-possible"
            checked={focus.includePossible}
            onChange={(e) => onPossible(e.currentTarget.checked)}
          />{" "}
          {text.possible}
        </label>
      </div>
      <button type="button" className="legend-clear" aria-label={text.clearLabel} onClick={onClear}>
        {text.clear}
      </button>
    </div>
  );
}
