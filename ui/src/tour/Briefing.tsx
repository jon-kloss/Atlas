// The briefing (#367; SDD 11.1; decision 0040 item 1): three short lines
// (what this is, its parts, its front door), then the other rows folded
// one click away. Every place a row names is a link that flies there.
// Repository text (quotes, paths, names) is inserted as text, never as HTML.

import { useId, useState, type ReactNode } from "react";
import type { Briefing, BriefingRow, NodeRef } from "../api/bindings.ts";
import { firstOpenStrings as t } from "../strings.ts";

/** How a place reads: its path, or its name, or "the repository". */
export function placeName(p: NodeRef): string {
  return p.path ?? (p.name !== "" ? p.name : t.repositoryRoot);
}

function Places({ places, onFly }: { places: NodeRef[]; onFly: (p: NodeRef) => void }) {
  if (places.length === 0) return null;
  return (
    <ul className="briefing-places">
      {places.map((p, i) => (
        <li key={i}>
          <button type="button" className="link-button" aria-label={t.flyTo(placeName(p))} onClick={() => onFly(p)}>
            {placeName(p)}
          </button>
        </li>
      ))}
    </ul>
  );
}

function Row({ row, onFly }: { row: BriefingRow; onFly: (p: NodeRef) => void }) {
  let body: ReactNode;
  if (row.missing != null && row.quote == null && row.lines.length === 0) {
    body = <p className="quiet briefing-missing">{row.missing}</p>;
  } else {
    body = (
      <>
        {row.quote && (
          <figure className="briefing-quote">
            <blockquote>
              {row.quote.text}
              {row.quote.cut && <span className="quiet"> {t.quoteCut}</span>}
            </blockquote>
            <figcaption className="quiet">
              <button
                type="button"
                className="link-button briefing-source"
                aria-label={t.flyTo(placeName(row.quote.file))}
                onClick={() => onFly(row.quote!.file)}
              >
                {t.quotedFrom(placeName(row.quote.file), row.quote.lines ?? null)}
              </button>
            </figcaption>
          </figure>
        )}
        {row.lines.map((line, i) => (
          <p key={i} className="briefing-line">
            {line}
          </p>
        ))}
        {row.missing != null && <p className="quiet briefing-missing">{row.missing}</p>}
      </>
    );
  }
  // A quote's file is its caption's link; the row's other places are listed.
  const quoted = row.quote?.file.id;
  const places = row.places.filter((p) => p.id !== quoted);
  return (
    <section className="briefing-row" data-row={row.kind} aria-label={t.row[row.kind]}>
      <h4>{t.row[row.kind]}</h4>
      {body}
      <Places places={places} onFly={onFly} />
    </section>
  );
}

export function BriefingView({
  briefing,
  onFly,
  linksPending = false,
  children,
}: {
  briefing: Briefing;
  onFly: (p: NodeRef) => void;
  /** The connections are still being found: rows that need them fill in later. */
  linksPending?: boolean;
  /** The tour offer, shown under the short form. */
  children?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const foldId = useId();
  const short = briefing.short
    .map((k) => briefing.rows.find((r) => r.kind === k))
    .filter((r): r is BriefingRow => r != null);
  const rest = briefing.rows.filter((r) => !briefing.short.includes(r.kind));
  return (
    <section className="briefing" aria-label={t.briefingLabel} data-testid="briefing">
      <h3>{t.briefingTitle}</h3>
      {linksPending && (
        <p className="quiet briefing-pending" data-testid="briefing-pending">
          {t.linksPending}
        </p>
      )}
      {short.map((r) => (
        <Row key={r.kind} row={r} onFly={onFly} />
      ))}
      {children}
      {(rest.length > 0 || briefing.purposes.length > 0) && (
        <>
          <button
            type="button"
            className="link-button briefing-fold"
            aria-expanded={open}
            aria-controls={foldId}
            onClick={() => setOpen((o) => !o)}
          >
            {open ? t.less : t.more}
          </button>
          <div id={foldId} hidden={!open} className="briefing-more">
            {briefing.purposes.length > 0 && (
              <section className="briefing-row" aria-label={t.purposesLabel} data-row="purposes">
                <h4>{t.purposesLabel}</h4>
                <dl className="briefing-purposes">
                  {briefing.purposes.map((p, i) => (
                    <div key={i} className="briefing-purpose">
                      <dt>
                        <button type="button" className="link-button" aria-label={t.flyTo(placeName(p.unit))} onClick={() => onFly(p.unit)}>
                          {placeName(p.unit)}
                        </button>
                      </dt>
                      <dd className={p.quoted ? "briefing-quoted" : undefined}>{p.text}</dd>
                    </div>
                  ))}
                </dl>
              </section>
            )}
            {rest.map((r) => (
              <Row key={r.kind} row={r} onFly={onFly} />
            ))}
          </div>
        </>
      )}
    </section>
  );
}
