// The inspector's content (#138, SDD 17.1): the header, the tabs and the
// Overview of the selected file or symbol. It fills the frame from #127 in
// the overlay layout and the right column in the docked layout. Nothing
// selected shows the repository's Shape (#139); modules, districts and
// regions have their own overviews.
//
// Slots for later stories: `actions` in the header ("Open in editor", #146)
// and more entries in `TABS` (Code, #143).

import { useId, useState, type ReactNode } from "react";
import { useSelection } from "../state/selectors.ts";
import { inspectorStrings as t } from "../strings.ts";
import { FileOverview } from "./FileOverview.tsx";
import { Header } from "./Header.tsx";
import { ModuleOverview } from "./overview/ModuleOverview.tsx";
import { RegionOverview } from "./overview/RegionOverview.tsx";
import { RepoOverview } from "./overview/RepoOverview.tsx";
import { UnitOverview } from "./overview/UnitOverview.tsx";
import { SymbolOverview } from "./SymbolOverview.tsx";
import { Tabs, panelId, tabId, type TabSpec } from "./Tabs.tsx";
import { useOverview } from "./useOverview.ts";
import "./inspector.css";

const TABS: readonly TabSpec[] = [{ id: "overview", label: t.tabOverview }];

export function Inspector({ actions }: { actions?: ReactNode }) {
  const selection = useSelection();
  const { shown, failed, pending } = useOverview(selection);
  const [tab, setTab] = useState("overview");
  const prefix = useId();
  if (selection == null) return <RepoOverview />;
  // Old content stays until the new answer is in; it is marked stale.
  const stale = shown != null && shown.id !== selection.id;
  return (
    <div className="inspector-content" data-testid="inspector-content">
      <Header node={selection} actions={actions} />
      <Tabs tabs={TABS} active={tab} onSelect={setTab} idPrefix={prefix} />
      <div
        role="tabpanel"
        id={panelId(prefix, tab)}
        aria-labelledby={tabId(prefix, tab)}
        aria-busy={pending}
        className={`inspector-panel${stale ? " is-stale" : ""}`}
        data-stale={stale ? "true" : undefined}
      >
        {failed && !pending && <p className="quiet">{t.noOverview}</p>}
        {shown?.overview.kind === "file" && <FileOverview data={shown.overview} />}
        {shown?.overview.kind === "symbol" && <SymbolOverview data={shown.overview} />}
        {shown?.overview.kind === "module" && <ModuleOverview data={shown.overview} />}
        {shown?.overview.kind === "unit" && <UnitOverview data={shown.overview} />}
        {shown?.overview.kind === "region" && <RegionOverview data={shown.overview} />}
        {shown == null && pending && <p className="quiet">{t.loading}</p>}
      </div>
    </div>
  );
}
