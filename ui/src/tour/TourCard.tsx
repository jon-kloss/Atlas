// One stop of the "Show me around" tour (#367; SDD 11.2): its title, its
// sentences from Rust, Back and Next, "Explore from here" and Close, and the
// features it hands the user to when they exist (features.ts). Escape
// closes the tour.

import { useEffect, useRef, type KeyboardEvent } from "react";
import type { Handoff, TourStop } from "../api/bindings.ts";
import { firstOpenStrings as t } from "../strings.ts";
import { shownHandoffs } from "./tour.ts";

export function TourCard({
  stop,
  index,
  stops,
  onBack,
  onNext,
  onExplore,
  onClose,
  onHandoff,
}: {
  stop: TourStop;
  index: number;
  stops: number;
  onBack: () => void;
  onNext: () => void;
  onExplore: () => void;
  onClose: () => void;
  onHandoff: (h: Handoff) => void;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  // Each stop takes the focus to its title, so a screen reader reads it.
  useEffect(() => {
    heading.current?.focus();
  }, [index]);
  const last = index + 1 >= stops;
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      onClose();
    }
  };
  const handoffs = shownHandoffs(stop);
  return (
    <section className="tour-card" role="region" aria-label={t.tourLabel} data-testid="tour-card" data-stop={stop.kind} onKeyDown={onKey}>
      <p className="quiet tour-count">{t.stopOf(index + 1, stops)}</p>
      <h3 ref={heading} tabIndex={-1}>
        {t.stop[stop.kind]}
      </h3>
      <div aria-live="polite">
        {stop.lines.map((line, i) => (
          <p key={i} className="tour-line">
            {line}
          </p>
        ))}
        {stop.missing != null && <p className="quiet tour-line">{stop.missing}</p>}
      </div>
      {handoffs.length > 0 && (
        <ul className="tour-handoffs">
          {handoffs.map((h, i) => (
            <li key={i}>
              <button type="button" className="link-button" onClick={() => onHandoff(h)}>
                {t.handoff[h.feature]}
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="tour-buttons">
        <button type="button" onClick={onBack} disabled={index === 0}>
          {t.back}
        </button>
        <button type="button" onClick={onNext} data-testid="tour-next">
          {last ? t.finish : t.next}
        </button>
      </div>
      <div className="tour-buttons tour-leave">
        <button type="button" className="link-button" onClick={onExplore}>
          {t.explore}
        </button>
        <button type="button" className="link-button" onClick={onClose}>
          {t.close}
        </button>
      </div>
    </section>
  );
}
