// The time-window control (#560, SDD 9): 30, 90, 365 days or all time. It sits
// in the legend and shows only for a lens that uses a window; the legend
// passes `null` for the others. Pure: the value and the change come in.

import { windowControl as t } from "../../strings/legend-top";

export type WindowChoice = "days30" | "days90" | "days365" | "all";

export const WINDOW_CHOICES: readonly WindowChoice[] = ["days30", "days90", "days365", "all"];

export function WindowControl({
  value,
  onChange,
}: {
  value: WindowChoice;
  onChange: (next: WindowChoice) => void;
}) {
  return (
    <div className="legend-window" role="group" aria-label={t.group} data-testid="legend-window">
      <span className="quiet legend-window-label">{t.label}</span>
      <div className="legend-window-choices">
        {WINDOW_CHOICES.map((c) => (
          <button
            key={c}
            type="button"
            className="legend-window-choice"
            aria-pressed={c === value}
            onClick={() => c !== value && onChange(c)}
          >
            {t[c]}
          </button>
        ))}
      </div>
    </div>
  );
}
