// The zoom ladder (#130): the five levels as buttons, the active one marked
// by `aria-current="step"`, a filled shape and a heavier weight (never colour
// alone, SDD 17.4). A level the project skips (SDD 4.2) is disabled.

import { api } from "../../api/client";
import { useLocation, useRepo } from "../../state/selectors";
import { levelTitle } from "../../strings/wording.ts";
import { LEVELS, rungName } from "./crumbs";

export function ZoomLadder() {
  const active = useLocation().level;
  const repo = useRepo();
  // An empty list means the page has not heard yet: offer all five.
  const has = repo?.levels && repo.levels.length > 0 ? repo.levels : LEVELS;
  return (
    <ol className="identity-ladder" aria-label="Zoom level">
      {LEVELS.map((level, i) => {
        const current = level === active;
        // The level in view is never disabled, whatever the list says.
        const disabled = !current && !has.includes(level);
        return (
          <li key={level}>
            <button
              type="button"
              className={`identity-button identity-rung${current ? " is-active" : ""}`}
              aria-label={disabled ? levelTitle(level, i + 1, false) : rungName(level)}
              aria-current={current ? "step" : undefined}
              disabled={disabled}
              title={levelTitle(level, i + 1, !disabled)}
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
