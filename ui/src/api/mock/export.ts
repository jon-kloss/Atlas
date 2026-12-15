// The mock export command (#475): no dialog and no file. It answers as
// Rust does after a save, with a made-up path; a test spies on
// `api.exportList` to see the table.

import { ApiFailure } from "../backend.ts";
import type { ExportFormat, ExportOutcome, ExportTable } from "../bindings.ts";

export interface MockExport {
  exportList(table: ExportTable, format: ExportFormat): Promise<ExportOutcome | null>;
}

export function createMockExport(): MockExport {
  return {
    async exportList(table, format) {
      // As Rust: a row that does not match the columns is refused.
      const bad = table.rows.findIndex((r) => r.length !== table.columns.length);
      if (bad >= 0) throw new ApiFailure({ code: "refused", message: `row ${bad + 1} does not match the columns` });
      return {
        path: `/mock/exports/${table.name}.${format}`,
        bytes: JSON.stringify(table.rows).length,
        rows: table.rows.length,
      };
    },
  };
}
