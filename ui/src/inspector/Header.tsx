// The inspector header (#138): the name of the selection, what it is, and its
// path in Plex Mono with the middle cut when long. `actions` is the slot for
// "Open in editor" (#146). Names and paths are text nodes only.

import type { ReactNode } from "react";
import type { NodeRef } from "../api/client.ts";
import { inspectorStrings as t } from "../strings.ts";
import { middleEllipsis } from "./overview.ts";

interface Props {
  node: NodeRef;
  actions?: ReactNode;
}

const KIND: Partial<Record<NodeRef["kind"], string>> = {
  file: t.kindFile,
  symbol: t.kindSymbol,
  module: t.kindModule,
  unit: t.kindUnit,
  region: t.kindRegion,
};

export function Header({ node, actions }: Props) {
  const kind = KIND[node.kind] ?? node.kind;
  return (
    <header className="inspector-header">
      <div className="inspector-title-row">
        <h2 className="inspector-name" data-testid="inspector-name">
          {node.name === "" ? kind : node.name}
        </h2>
        {actions != null && <div className="inspector-actions">{actions}</div>}
      </div>
      <p className="inspector-kind">{kind}</p>
      {node.path != null && (
        <p className="inspector-path" title={node.path} data-testid="inspector-path">
          {middleEllipsis(node.path)}
        </p>
      )}
    </header>
  );
}
