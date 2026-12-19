// The bottom-right status area (#136, SDD 17.1): index state with its stage
// and count, the parse-problem count, and the frame rate when it is on. AI
// state and the agent count are not here: they belong to M4 and M5.
// The notices and the parse-problem list sit beside it.

import { useRef, useState } from "react";
import "./status.css";
import {
  useChangedFiles,
  useFrameRate,
  useHistory,
  useIndex,
  useLinks,
  useLowPower,
  useRepo,
} from "../../state/selectors.ts";
import { StatusArea as StatusFrame } from "../Regions.tsx";
import { Notices } from "./Notices.tsx";
import { ParseProblems } from "./ParseProblems.tsx";
import { activeNotices, frameRateLabel, problemsLabel, scipLabel, statusLine } from "./status.ts";
import { statusStrings } from "../../strings.ts";

export function StatusRegion() {
  const index = useIndex();
  const repo = useRepo();
  const lowPower = useLowPower();
  const fps = useFrameRate();
  const generation = useChangedFiles().generation;
  const links = useLinks();
  const history = useHistory();
  const [listOpen, setListOpen] = useState(false);
  const problemsButton = useRef<HTMLButtonElement>(null);
  const statusLineRef = useRef<HTMLDivElement>(null);

  const line = statusLine(index, repo, links, history);
  const scip = index.phase === "ready" ? scipLabel(links) : null;
  const problems = problemsLabel(index.parseProblems);
  const open = listOpen && problems != null;
  // The list closes for good when the last problem goes, so a later one does
  // not open it again.
  if (listOpen && problems == null) setListOpen(false);

  return (
    <>
      <div className="status-stack">
        <Notices
          key={repo?.rootLabel ?? ""}
          ids={activeNotices(index, repo, lowPower, history)}
          error={index.error ?? null}
          history={history}
          onDismiss={() => statusLineRef.current?.focus()}
        />
        {open && (
          <ParseProblems
            count={index.parseProblems}
            generation={generation}
            onClose={() => {
              setListOpen(false);
              problemsButton.current?.focus();
            }}
          />
        )}
      </div>
      <StatusFrame>
        {/* Notices have no opener. Keep focus beside them in either layout without adding a Tab stop. */}
        <div ref={statusLineRef} tabIndex={-1} className="status-line" data-kind={line.kind}>
          {line.kind === "updating" && <span className="status-pulse" aria-hidden="true" />}
          {line.kind === "error" ? (
            <button
              type="button"
              className="status-button is-error"
              onClick={() => document.getElementById("index-error-notice")?.focus()}
            >
              {line.text}
            </button>
          ) : (
            <span className="status-text" data-testid="status-text">
              {line.text}
            </span>
          )}
          {problems != null && (
            <button
              ref={problemsButton}
              type="button"
              className="status-button"
              aria-expanded={open}
              onClick={() => setListOpen(!open)}
            >
              {problems}
            </button>
          )}
          {scip != null && (
            <span
              className="status-scip"
              data-testid="status-scip"
              data-phase={links.scip?.phase}
              // The whole text shows, wrapped; a very long reason scrolls,
              // so the keyboard must reach it.
              tabIndex={0}
              role="group"
              aria-label={statusStrings.scip.label}
            >
              {scip}
            </span>
          )}
          {fps != null && (
            <span className="status-fps" data-testid="status-fps">
              {frameRateLabel(fps)}
            </span>
          )}
          {/* Heard on a change of stage or phase only, not on every count. */}
          <span className="visually-hidden" role="status" aria-live="polite">
            {line.announce}
          </span>
        </div>
      </StatusFrame>
    </>
  );
}
