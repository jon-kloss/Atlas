// Rows of a `text:` result (#485): the file or symbol and up to three of its
// matching lines. Everything is repository text: inserted as text.
import type { ReactNode } from "react";
import type { TextColumn, TextHit } from "../api/bindings";
import { search as base } from "../strings";
import { searchResults as text } from "../strings/search-results";
import { COLUMNS } from "./kept";

export function TextRow({ hit }: { hit: TextHit }): ReactNode {
  return (
    <>
      <span className="search-kind quiet">{hit.kind === "file" ? base.kindFile : base.kindSymbol}</span>
      <span className="search-name">{hit.name}</span>
      <span className="search-path quiet">{hit.path}</span>
      <span className="search-lines">
        {hit.lines.map((l) => (
          <span key={l.line} className="search-line">
            <span className="quiet">{text.line(l.line)}</span> <code>{l.text}</code>
          </span>
        ))}
        {hit.matchingLines > hit.lines.length ? (
          <span className="search-more quiet">{text.moreLines(hit.matchingLines - hit.lines.length)}</span>
        ) : null}
      </span>
    </>
  );
}

/** Kind chips: toggle which sorts of text are listed; none pressed lists all. */
export function TextChips({
  shown,
  onToggle,
}: {
  shown: ReadonlySet<TextColumn>;
  onToggle: (c: TextColumn) => void;
}): ReactNode {
  return (
    <div className="search-chips" role="group" aria-label={text.chipsLabel}>
      {COLUMNS.map((c) => (
        <button
          key={c}
          type="button"
          className="search-chip"
          aria-pressed={shown.has(c)}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onToggle(c)}
        >
          <ChipCheck />
          {text.chip[c]}
        </button>
      ))}
    </div>
  );
}

/** The check mark of a chip that is on: the state is not shown by colour alone (#521). */
export function ChipCheck(): ReactNode {
  return (
    <svg className="search-chip-check" width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
      <path d="M1.5 5.2l2.3 2.3 4.7-5" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
