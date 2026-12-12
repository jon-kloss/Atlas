// Takes the map to a node from a row of a list (#136): selects it and flies
// the camera to it.

import { api, type NodeId } from "../../api/client.ts";

export async function goToNode(node: NodeId): Promise<void> {
  await api.select(node);
  await api.flyTo({ node });
}
