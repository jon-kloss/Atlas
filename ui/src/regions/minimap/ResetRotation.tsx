// Reset rotation (#293, decision 0036): a small button on the minimap, shown
// only while the view is rotated. One activation turns the camera back to
// its starting heading.

import { api } from "../../api/client";
import { useCamera } from "../../state/selectors";
import { isRotated } from "./geometry";
import { MINIMAP } from "./strings";

export function ResetRotation() {
  const { heading } = useCamera();
  if (!isRotated(heading)) return null;
  return (
    <button
      type="button"
      className="reset-rotation"
      aria-label={MINIMAP.resetRotation}
      title={MINIMAP.resetRotation}
      onClick={(e) => {
        // The button leaves the page once the heading is 0: keep keyboard focus on the minimap.
        e.currentTarget.closest(".minimap")?.querySelector("canvas")?.focus();
        api.setHeading(0).catch((e: unknown) => {
          console.error("atlas: could not reset the rotation", e);
        });
      }}
    >
      <svg viewBox="-12 -12 24 24" width="16" height="16" aria-hidden="true" focusable="false">
        <path d="M-6 -4 A8 8 0 1 1 -6 4" className="reset-rotation-arc" />
        <path d="M-10 -5 L-5 -5 L-7 -9 Z" className="reset-rotation-head" />
      </svg>
      <span>{MINIMAP.resetRotation}</span>
    </button>
  );
}
