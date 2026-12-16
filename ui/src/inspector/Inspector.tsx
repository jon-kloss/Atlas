// The inspector's content (#138, SDD 17.1): the header, the tabs and the
// Overview of the selected file or symbol. It fills the frame from #127 in
// the overlay layout and the right column in the docked layout. Nothing
// selected shows the repository's Shape (#139); modules, districts and
// regions have their own overviews.
//
// Slots for later stories: `actions` in the header ("Open in editor", #146)
// and more entries in `TABS` (Connections, History and Notes come later).

import { useEffect, useId, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { api, type NodeRef } from "../api/client.ts";
import { AUTO_OPEN_AT_CODE_LEVEL } from "../code/constants.ts";
import { CodeTab, type CodeTarget } from "../code/CodeTab.tsx";
import { codeSession } from "../code/session.ts";
import { useCodeRequest, useConnection, useLocation, useSelection } from "../state/selectors.ts";
import { codeStrings, connectionsStrings, inspectorStrings as t } from "../strings.ts";
import { historyStrings } from "../strings/history.ts";
import { ConnectionsTab } from "./ConnectionsTab.tsx";
import { HistoryTab } from "./history/HistoryTab.tsx";
import { CONNECTIONS_TAB, onShowConnectionsTab } from "./showTab.ts";
import { OpenInEditor } from "./OpenInEditor.tsx";
import { FileOverview } from "./FileOverview.tsx";
import { Header } from "./Header.tsx";
import { ModuleOverview } from "./overview/ModuleOverview.tsx";
import { RegionOverview } from "./overview/RegionOverview.tsx";
import { RepoOverview } from "./overview/RepoOverview.tsx";
import { UnitOverview } from "./overview/UnitOverview.tsx";
import { SymbolOverview } from "./SymbolOverview.tsx";
import { Tabs, panelId, tabId, type TabSpec } from "./Tabs.tsx";
import { useOverview } from "./useOverview.ts";
import { TourReturnBar } from "../tour/FirstOpenPanel.tsx";
import "./inspector.css";

const HISTORY_TAB = "history";

const TABS: readonly TabSpec[] = [
  { id: "overview", label: t.tabOverview },
  { id: "code", label: codeStrings.tabCode },
  { id: CONNECTIONS_TAB, label: connectionsStrings.tab },
  { id: HISTORY_TAB, label: historyStrings.tab },
];

const readable = (n: NodeRef | null | undefined): n is NodeRef => n?.kind === "file" || n?.kind === "symbol";

export function Inspector({ actions }: { actions?: ReactNode }) {
  const picked = useSelection();
  // A file with unsaved edits stays in the panel when it leaves the index (the
  // selection is cleared by Rust): the edits are not dropped, and Save writes
  // the file again (#352). A plain deselect still closes the panel.
  useSyncExternalStore(codeSession.subscribe, codeSession.getSnapshot);
  const [heldNode, setHeld] = useState<NodeRef | null>(null);
  const previous = useRef<NodeRef | null>(null);
  useEffect(() => {
    const before = previous.current;
    previous.current = picked;
    if (picked != null) {
      setHeld(null);
      return;
    }
    if (before == null || !codeSession.unsaved().some((t) => t.node === before.id)) return;
    let live = true;
    api
      .getOverview(before.id)
      .catch(() => live && setHeld(before));
    return () => {
      live = false;
    };
  }, [picked]);
  const held = picked == null && heldNode != null && codeSession.unsaved().some((t) => t.node === heldNode.id);
  const selection = held ? heldNode : picked;
  const { shown, failed, pending } = useOverview(picked);
  const [chosen, setTab] = useState("overview");
  const tab = held ? "code" : chosen;
  const prefix = useId();
  // The button is gone once the tab opens: focus moves to the tab (#566).
  // Only when the tab really changes: the effect that moves focus runs on a change of tab.
  const showAll = () => {
    if (!held && tab !== CONNECTIONS_TAB) refocus.current = true;
    setTab(CONNECTIONS_TAB);
  };
  const showAllRef = useRef(showAll);
  showAllRef.current = showAll;
  // At the Code zoom level the panel opens on the code at the symbol in view
  // (SDD 4.2 level 5), until the selection moves to something else.
  const location = useLocation();
  const [atLevel, setAtLevel] = useState<{ node: NodeRef; selectionId: string | null } | null>(null);
  const lastLevel = useRef(location.level);
  const selectionId = useRef<string | null>(null);
  selectionId.current = selection?.id ?? null;
  useEffect(() => {
    const entered = location.level === "code" && lastLevel.current !== "code";
    lastLevel.current = location.level;
    const node = location.symbol ?? location.file;
    if (!AUTO_OPEN_AT_CODE_LEVEL || !entered || !node) return;
    setAtLevel({ node, selectionId: selectionId.current });
    setTab("code");
  }, [location.level, location.symbol, location.file]);
  // "Show all" in the Overview and a connection row switch tabs (#448).
  const [jump, setJump] = useState<{ selectionId: string | null; target: CodeTarget } | null>(null);
  useEffect(() => onShowConnectionsTab(() => showAllRef.current()), []);
  // A request to show code at a line (#528), from any webview: acted on once
  // per `seq`. The `seq` at mount is the baseline, so a request made before
  // this page loaded does not open anything now.
  const request = useCodeRequest();
  const connection = useConnection();
  const seenRequest = useRef<number | null>(null);
  useEffect(() => {
    // The baseline is the first live snapshot's request, not the empty
    // mirror before it: an old request never opens anything on load.
    if (connection !== "live") return;
    if (seenRequest.current === null) {
      seenRequest.current = request?.seq ?? 0;
      return;
    }
    if (!request || request.seq <= seenRequest.current) return;
    seenRequest.current = request.seq;
    const target: CodeTarget = { ...request.file, line: request.line, seq: request.seq };
    // The jump shows the requested file whatever is selected; a later change
    // of selection drops it (below).
    setJump({ selectionId: null, target });
    setTab("code");
  }, [request, connection]);
  // A jump from a connection row is used once: leaving the Code tab drops it.
  useEffect(() => {
    if (tab !== "code") setJump(null);
  }, [tab]);
  // A code request's jump ends when the selection moves to something else.
  const pickedId = selection?.id ?? null;
  useEffect(() => {
    setJump((j) => (j && j.selectionId === null ? null : j));
  }, [pickedId]);
  // A new tab starts at the top of the column, so the tabs stay in view (#533),
  // and a tab opened from a row keeps the keyboard user's place: the row is gone,
  // so focus moves to the tab (#533).
  const content = useRef<HTMLDivElement>(null);
  const refocus = useRef(false);
  useEffect(() => {
    const body = content.current?.closest(".inspector-body");
    if (body) body.scrollTop = 0;
    if (refocus.current) {
      refocus.current = false;
      document.getElementById(tabId(prefix, tab))?.focus();
    }
  }, [tab, prefix]);
  if (selection == null) return <RepoOverview />;
  const codeTarget: CodeTarget | null =
    jump && (jump.selectionId === null || jump.selectionId === selection.id)
      ? jump.target
      : atLevel && atLevel.selectionId === selection.id
        ? atLevel.node
        : readable(selection)
          ? selection
          : null;
  // Old content stays until the new answer is in; it is marked stale.
  const stale = shown != null && shown.id !== selection.id;
  return (
    <div className="inspector-content" data-testid="inspector-content" ref={content}>
      <TourReturnBar />
      <Header
        node={selection}
        actions={
          <>
            {actions}
            <OpenInEditor node={selection} />
          </>
        }
      />
      <Tabs tabs={TABS} active={tab} onSelect={setTab} idPrefix={prefix} />
      <div
        role="tabpanel"
        id={panelId(prefix, tab)}
        aria-labelledby={tabId(prefix, tab)}
        aria-busy={pending}
        className={`inspector-panel${stale ? " is-stale" : ""}`}
        data-stale={stale ? "true" : undefined}
      >
        {tab === "code" && <CodeTab target={codeTarget} />}
        {tab === CONNECTIONS_TAB && (
          <ConnectionsTab
            selection={selection}
            onOpenCode={(target) => {
              setJump({ selectionId: selection.id, target });
              refocus.current = !held;
              setTab("code");
            }}
          />
        )}
        {tab === HISTORY_TAB && <HistoryTab selection={selection} />}
        {tab === "overview" && readable(selection) && (
          <button type="button" className="link-button inspector-show-code" onClick={() => setTab("code")}>
            {codeStrings.showCode}
          </button>
        )}
        {tab === "overview" && failed && !pending && <p className="quiet">{t.noOverview}</p>}
        {tab === "overview" && shown?.overview.kind === "file" && <FileOverview data={shown.overview} onShowAll={showAll} />}
        {tab === "overview" && shown?.overview.kind === "symbol" && <SymbolOverview data={shown.overview} onShowAll={showAll} />}
        {tab === "overview" && shown?.overview.kind === "module" && <ModuleOverview data={shown.overview} onShowAll={showAll} />}
        {tab === "overview" && shown?.overview.kind === "unit" && <UnitOverview data={shown.overview} />}
        {tab === "overview" && shown?.overview.kind === "region" && <RegionOverview data={shown.overview} />}
        {tab === "overview" && shown == null && pending && <p className="quiet">{t.loading}</p>}
      </div>
    </div>
  );
}
