// The Overview tab of a symbol (#138): signature, kind, lines, the class it
// is in and a link to its file. The signature is source text: a text node in
// a `pre` that wraps, never markup.

import { api, type SymbolOverview as SymbolData } from "../api/client.ts";
import { inspectorStrings as t } from "../strings.ts";
import { formatCount } from "./overview.ts";
import { EdgeRows } from "./overview/EdgeRows.tsx";
import { useConnections } from "./overview/useConnections.ts";

function select(id: string) {
  void api.select(id).catch((e: unknown) => console.error("atlas: could not select", e));
}

export function SymbolOverview({ data, onShowAll }: { data: SymbolData; onShowAll?: () => void }) {
  const connections = useConnections(data.node, data.file.id);
  const kind = t.symbolKind[data.subkind as keyof typeof t.symbolKind] ?? data.subkind;
  const length = Math.max(data.endLine - data.startLine + 1, 1);
  return (
    <div className="overview">
      <h3 className="overview-label">{t.rowSignature}</h3>
      <pre className="overview-signature" data-testid="signature">
        {data.signature ?? t.signatureNone}
      </pre>
      <dl className="overview-facts">
        <dt>{t.rowKindOfSymbol}</dt>
        <dd>{kind}</dd>
        <dt>{t.rowLinesOfSymbol}</dt>
        <dd>{t.symbolLines(formatCount(data.startLine), formatCount(data.endLine))}</dd>
        <dt>{t.rowLength}</dt>
        <dd>{t.symbolLength(length)}</dd>
        {data.parent != null && (
          <>
            <dt>{t.rowContainedIn}</dt>
            <dd>
              <button
                type="button"
                className="link-button"
                aria-label={t.parentLink(data.parent.name)}
                onClick={() => select(data.parent!.id)}
              >
                {data.parent.name}
              </button>
            </dd>
          </>
        )}
        <dt>{t.rowFile}</dt>
        <dd>
          <button
            type="button"
            className="link-button inspector-file-link"
            aria-label={t.fileLink(data.file.name)}
            onClick={() => select(data.file.id)}
          >
            {data.file.path ?? data.file.name}
          </button>
        </dd>
      </dl>
      <EdgeRows section="callers" title={t.callersTitle} state={connections} onShowAll={onShowAll} />
      <EdgeRows section="callees" title={t.calleesTitle} state={connections} onShowAll={onShowAll} />
    </div>
  );
}
