// Languages of a container as a small table with the share in text (#139):
// never colour alone (SDD 17.4). Counts come as text from Rust.

import type { LanguageShare } from "../../api/client.ts";
import { inspectorStrings as t } from "../../strings.ts";
import { languageRows } from "../overview.ts";

export function Languages({ languages, totalLines }: { languages: readonly LanguageShare[]; totalLines: string }) {
  const rows = languageRows(languages, totalLines);
  return (
    <section className="overview-languages" aria-label={t.languagesLabel}>
      <h3>{t.languagesTitle}</h3>
      {rows.length === 0 ? (
        <p className="quiet">{t.languagesNone}</p>
      ) : (
        <table className="overview-table">
          <thead>
            <tr>
              <th scope="col">{t.languageHead}</th>
              <th scope="col">{t.languageFilesHead}</th>
              <th scope="col">{t.languageLinesHead}</th>
              <th scope="col">
                <span className="visually-hidden">{t.languageShareHead}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.name} data-testid="language-row">
                <th scope="row">{r.name}</th>
                <td>{r.files}</td>
                <td>{r.lines}</td>
                <td>{t.languageShare(r.share)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
