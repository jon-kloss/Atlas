// The compass (#134, SDD 10): on the minimap, north never changes; the
// needle shows where north is on the screen, and one click turns the camera
// north.

import { api } from "../../api/client";
import { useCamera } from "../../state/selectors";
import { atNorth, headingDegrees, needleAngle } from "./geometry";
import { MINIMAP, compassTitle } from "./strings";

export function Compass() {
  const { heading } = useCamera();
  const degrees = headingDegrees(heading);
  return (
    <button
      type="button"
      className="compass"
      aria-label={MINIMAP.resetRotation}
      title={compassTitle(atNorth(heading) ? 0 : degrees)}
      onClick={() => {
        api.setHeading(0).catch((e: unknown) => {
          console.error("atlas: could not turn the camera north", e);
        });
      }}
    >
      <svg className="compass-dial" viewBox="-12 -12 24 24" aria-hidden="true" focusable="false">
        <circle r="11" className="compass-ring" />
        <g className="compass-needle" data-testid="compass-needle" transform={`rotate(${(needleAngle(heading) * 180) / Math.PI})`}>
          <path d="M0 -9 L3 1 L0 -1 L-3 1 Z" className="compass-north" />
          <path d="M0 9 L3 1 L0 -1 L-3 1 Z" className="compass-south" />
        </g>
      </svg>
      <span className="compass-n" aria-hidden="true">
        {MINIMAP.north}
      </span>
    </button>
  );
}
