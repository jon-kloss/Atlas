// What the identity bar holds (#130): repository, branch, breadcrumb, zoom
// ladder. One component for the overlay region and, once the docked layout
// (#128) lands, for its top bar.

import { Breadcrumb } from "./Breadcrumb";
import { RepoBadge } from "./RepoBadge";
import { ZoomLadder } from "./ZoomLadder";
import "./identity.css";

export function IdentityContent() {
  return (
    <div className="identity-content">
      <RepoBadge />
      <Breadcrumb />
      <ZoomLadder />
    </div>
  );
}
