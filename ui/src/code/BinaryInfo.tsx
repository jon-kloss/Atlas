// What the Code tab shows for a file with no text (#143, SDD 13.1): its
// metadata. The name is repository text, inserted as text.

import type { FileMeta } from "../api/client.ts";
import { codeStrings as t } from "../strings.ts";
import { formatCount } from "../inspector/overview.ts";

export function BinaryInfo({ meta }: { meta: FileMeta }) {
  return (
    <div className="code-binary" data-testid="code-binary">
      <h3 className="overview-label">{meta.binary ? t.binaryTitle : t.readOnly.tooLarge}</h3>
      <dl className="overview-facts">
        <dt>{t.rowName}</dt>
        <dd>{meta.name}</dd>
        <dt>{t.rowSize}</dt>
        <dd>{t.size(formatCount(meta.len ?? 0))}</dd>
        <dt>{t.rowKind}</dt>
        <dd>{meta.binary ? t.kindBinary : t.kindTooBig}</dd>
      </dl>
      <p className="quiet">{meta.binary ? t.binaryNote : t.tooBig(formatCount(meta.textLimit ?? 0))}</p>
    </div>
  );
}
