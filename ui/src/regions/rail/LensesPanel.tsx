// The Lenses panel (#135): a radio group of the available lenses. Choosing
// one asks Rust (`set_lens`); the mark follows the `lensChanged` event that
// comes back, so the panel always shows what Rust holds.

import { api } from "../../api/client";
import { useLens } from "../../state/selectors";
import * as text from "../../strings";
import { useLensInfos } from "../lensInfo";

export function LensesPanel() {
  const active = useLens();
  const { lenses, failed, loaded } = useLensInfos();
  return (
    <div className="tool-panel-body" id="tool-panel-lenses">
      <h2 className="tool-panel-title">{text.rail.lensesPanel}</h2>
      <p className="quiet">{text.rail.lensesHint}</p>
      {!loaded && <p className="quiet">{text.rail.loading}</p>}
      {failed && <p role="alert">{text.rail.loadFailed}</p>}
      <div role="radiogroup" aria-label={text.rail.lensesGroup} className="lens-list">
        {lenses.map((lens) => (
          <label key={lens.id} className={`lens-option${lens.id === active ? " is-active" : ""}`}>
            <input
              type="radio"
              name="lens"
              value={lens.id}
              checked={lens.id === active}
              // The browser scrolls only the small radio into view; the whole
              // option, with its ring, must be in view (#564).
              onFocus={(e) => {
                // Keyboard focus only: a click must not move the option under the pointer.
                if (e.currentTarget.matches(":focus-visible")) e.currentTarget.closest("label")?.scrollIntoView?.({ block: "nearest" });
              }}
              onChange={() => {
                void api.setLens(lens.id).catch((e: unknown) => {
                  console.error("atlas: could not set the lens", e);
                });
              }}
            />
            <span className="lens-name">{lens.name}</span>
            <span className="lens-means quiet">{lens.heightMeans}</span>
          </label>
        ))}
      </div>
    </div>
  );
}
