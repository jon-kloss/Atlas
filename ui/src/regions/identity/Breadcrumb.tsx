// The breadcrumb (#130): the unit, module, file and symbol under the centre
// of the view, each a button that flies to it. Selects only `location`, so
// camera events do not render it. Names are repository text: React text
// nodes inside <bdi> (SDD 18.8), so a name with markup is shown literally
// and one with direction controls cannot reorder the separators.

import { Fragment } from "react";
import { api } from "../../api/client";
import { useLocation, useRepo } from "../../state/selectors";
import { segmentName, segments, shown } from "./crumbs";

export function Breadcrumb() {
  const location = useLocation();
  const repo = useRepo();
  const list = segments(location, repo?.name);
  if (list.length === 0) return null;
  return (
    <nav className="identity-crumbs" aria-label="Location">
      <ol>
        {list.map((segment, i) => {
          const last = i === list.length - 1;
          return (
            <Fragment key={segment.kind}>
              <li className={last ? "is-last" : undefined}>
                <button
                  type="button"
                  className="identity-button identity-crumb"
                  aria-label={segmentName(segment)}
                  aria-current={last ? "location" : undefined}
                  title={segment.label}
                  onClick={() =>
                    void api
                      .flyTo({ node: segment.node.id, level: segment.level })
                      .catch((e: unknown) => console.error("atlas: fly to failed", e))
                  }
                >
                  <bdi>{shown(segment, last)}</bdi>
                </button>
              </li>
              {!last && (
                <li className="identity-sep" aria-hidden="true" role="presentation">
                  /
                </li>
              )}
            </Fragment>
          );
        })}
      </ol>
    </nav>
  );
}
