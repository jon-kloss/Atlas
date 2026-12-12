// The zoom ladder (#130): the five levels as buttons, the active one marked
// by `aria-current="step"`, a filled shape and a heavier weight (never colour
// alone, SDD 17.4). A level the project skips (SDD 4.2) is disabled.

import { api } from "../../api/client";
import { useLocation, useRepo } from "../../state/selectors";
import { LEVELS, levelName, rungName } from "./breadcrumb";

export function ZoomLadder() {
  const active = useLocation().level;
  const repo = useRepo();
  // Until the page hears which levels exist, offer all five.
  const has = repo?.levels && repo.levels.length > 0 ? repo.levels : LEVELS;
  return (
    <ol className="identity-ladder" aria-label="Zoom level">
      {LEVELS.map((level, i) => {
        const disabled = !has.includes(level);
        const current = level === active;
        return (
          <li key={level}>
            <button
              type="button"
              className={`identity-button identity-rung${current ? " is-active" : ""}`}
              aria-label={rungName(level)}
              aria-current={current ? "step" : undefined}
              disabled={disabled}
              title={disabled ? `${levelName(level)}: not used by this project` : levelName(level)}
              onClick={() =>
                void api.jumpToLevel(level).catch((e: unknown) => console.error("atlas: jump to level failed", e))
              }
            >
              <span aria-hidden="true">{i + 1}</span>
            </button>
          </li>
        );
      })}
    </ol>
  );
}
