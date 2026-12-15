// Rows of a topic result (#485, decision 0038): the file, and why it
// matched. Reasons are repository text: inserted as text.
import type { ReactNode } from "react";
import type { Strength, TopicHit } from "../api/bindings";
import { search as base } from "../strings";
import { searchResults as text } from "../strings/search-results";
import { STRENGTHS } from "./kept";
import { ChipCheck } from "./TextHits";

/** Reasons shown under a row; the rest are "N more reasons". */
export const REASONS_SHOWN = 2;

export function TopicRow({ hit }: { hit: TopicHit }): ReactNode {
  const hidden = Math.max(0, hit.reasons.length - REASONS_SHOWN) + hit.moreReasons;
  return (
    <>
      <span className="search-kind quiet">{base.kindFile}</span>
      <span className="search-name">{hit.path}</span>
      <span className="search-lines">
        {hit.reasons.slice(0, REASONS_SHOWN).map((r, i) => (
          <span key={i} className="search-line">
            <span>{r.text}</span>
            {/* The row's name says "in N places" (rowLabel). */}
            {r.count > 1 && (
              <>
                {" "}
                <span className="quiet" aria-hidden="true">
                  {text.places(r.count)}
                </span>
              </>
            )}
            {r.line != null && (
              <>
                {" "}
                <span className="quiet">{text.line(r.line.line)}</span> <code>{r.line.text}</code>
              </>
            )}
          </span>
        ))}
        {hidden > 0 && <span className="search-line quiet">{text.moreReasons(hidden)}</span>}
      </span>
    </>
  );
}

export function TopicChips({
  shown,
  onToggle,
}: {
  shown: ReadonlySet<Strength>;
  onToggle: (s: Strength) => void;
}): ReactNode {
  return (
    <div className="search-chips" role="group" aria-label={text.chipsLabel}>
      {STRENGTHS.map((s) => (
        <button
          key={s}
          type="button"
          className="search-chip"
          aria-pressed={shown.has(s)}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onToggle(s)}
        >
          <ChipCheck />
          {text.chip[s]}
        </button>
      ))}
    </div>
  );
}
