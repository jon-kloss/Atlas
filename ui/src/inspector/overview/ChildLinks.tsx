// Links to the modules or districts inside a container (#139). Each one
// selects the node and flies there.

import type { NodeRef } from "../../api/client.ts";
import { goToNode } from "../../regions/status/goto.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { formatCount } from "../overview.ts";

interface Props {
  title: string;
  label: string;
  nodes: readonly NodeRef[];
  total: number;
}

export function ChildLinks({ title, label, nodes, total }: Props) {
  return (
    <section className="overview-children" aria-label={label}>
      <h3>{title}</h3>
      <ul className="overview-links">
        {nodes.map((n) => (
          <li key={n.id}>
            <button
              type="button"
              className="link-button inspector-file-link"
              aria-label={t.childLink(n.path ?? n.name)}
              data-testid="child-link"
              onClick={() =>
                void goToNode(n.id).catch((e: unknown) => console.error("atlas: could not go to the node", e))
              }
            >
              {n.path ?? n.name}
            </button>
          </li>
        ))}
      </ul>
      {total > nodes.length && (
        <p className="quiet">{t.childrenPartial(formatCount(nodes.length), formatCount(total))}</p>
      )}
    </section>
  );
}
