// What the identity bar holds (#130): repository, branch, breadcrumb, zoom
// ladder. One component for the overlay region and the docked top bar
// (#128).

import { Breadcrumb } from "./Breadcrumb";
import { RepoBadge } from "./RepoBadge";
import { ZoomLadder } from "./ZoomLadder";

export function IdentityContent() {
  return (
    <div className="identity-content">
      <RepoBadge />
      <Breadcrumb />
      <ZoomLadder />
    </div>
  );
}
