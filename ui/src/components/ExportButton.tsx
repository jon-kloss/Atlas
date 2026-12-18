// Export a list as CSV or JSON (#475, SDD 15.3). Two buttons and a status
// line. `table` is read when a button is pressed, so the file holds the list
// as it is then; the save dialog belongs to Rust, which answers `null` when
// the user cancels (nothing is said then). A later list needs one line:
// `<ExportButton table={() => theTable} />`.

import { useEffect, useRef, useState } from "react";
import { api } from "../api/client";
import { ApiFailure } from "../api/backend";
import type { ExportFormat, ExportTable } from "../api/bindings";
import * as text from "../strings";

const number = new Intl.NumberFormat("en-US");

export interface ExportChoice {
  id: string;
  label: string;
  table: () => ExportTable;
  limited?: boolean;
}

/** One set of buttons above a grouped or windowed list, outside its rows. */
export function ExportChoices({ choices, filter = "" }: { choices: ExportChoice[]; filter?: string }) {
  const [selected, select] = useState("");
  const choice = choices.find((c) => c.id === selected) ?? choices[0];
  if (!choice) return null;
  return (
    <>
      {choices.length > 1 && (
        <select className="export-choice" aria-label={text.exporting.list} value={choice.id}
          onChange={(e) => select(e.currentTarget.value)}>
          {choices.map((c) => <option key={c.id} value={c.id}>{c.label}</option>)}
        </select>
      )}
      <ExportButton key={choice.id + filter} table={choice.table} listLabel={choice.label}
        note={choice.limited ? text.exporting.limited : null} />
    </>
  );
}

type Status = { kind: "idle" } | { kind: "saving" } | { kind: "saved"; message: string } | { kind: "error"; message: string };

/** `note`: a line under the buttons, such as that the list was cut. Key the button on what the list is about, so a new list starts with no status. */
export function ExportButton({ table, note, listLabel }: { table: () => ExportTable; note?: string | null; listLabel?: string }) {
  const [status, setStatus] = useState<Status>({ kind: "idle" });
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const buttons = useRef<Record<ExportFormat, HTMLButtonElement | null>>({ csv: null, json: null });

  const run = (format: ExportFormat) => {
    if (status.kind === "saving") return;
    const back = () => buttons.current[format]?.focus();
    setStatus({ kind: "saving" });
    api.exportList(table(), format).then(
      (outcome) => {
        if (!alive.current) return;
        back();
        setStatus(
          outcome
            ? { kind: "saved", message: text.exporting.saved(number.format(outcome.rows), outcome.rows, outcome.path) }
            : { kind: "idle" },
        );
      },
      (e: unknown) => {
        if (!alive.current) return;
        back();
        setStatus({ kind: "error", message: e instanceof ApiFailure ? e.error.message : text.exporting.failed });
      },
    );
  };

  const busy = status.kind === "saving";
  return (
    <div className="export" role="group" aria-label={listLabel ? text.exporting.forList(listLabel) : text.exporting.group}>
      <div className="export-buttons">
        <button type="button" className="export-button" ref={(el) => {
            buttons.current.csv = el;
          }} aria-disabled={busy} onClick={() => run("csv")}>
          {text.exporting.csv}
        </button>
        <button type="button" className="export-button" ref={(el) => {
            buttons.current.json = el;
          }} aria-disabled={busy} onClick={() => run("json")}>
          {text.exporting.json}
        </button>
      </div>
      <p className="quiet tool-note">{text.exporting.note}</p>
      {note ? <p className="quiet tool-note" data-testid="export-partial">{note}</p> : null}
      <p className={`quiet tool-note export-status${status.kind === "error" ? " is-error" : ""}`} aria-live="polite" role={status.kind === "error" ? "alert" : undefined} data-testid="export-status">
        {status.kind === "saving" ? text.exporting.saving : status.kind === "saved" || status.kind === "error" ? status.message : ""}
      </p>
    </div>
  );
}
