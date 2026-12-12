// Takes the map to a node from a row of a list (#136): selects it and, once
// the navigation commands exist (#129), flies the camera to it. Until then
// only the selection moves; this is the one place that changes when #129
// lands.

import { api, type NodeId } from "../../api/client.ts";

interface Flies {
  flyTo?: (node: NodeId) => Promise<void>;
}

export async function goToNode(node: NodeId): Promise<void> {
  await api.select(node);
  await (api as Flies).flyTo?.(node);
}
