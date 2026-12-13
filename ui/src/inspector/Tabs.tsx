// A tab list with roving focus (#138): one tab stop, the arrow keys, Home and
// End move between tabs. In M1 there is one tab, Overview; the Code tab
// (#143) joins it, and Connections, History and Notes come with their
// milestones (SDD 17.1).

import { useRef, type KeyboardEvent } from "react";
import { inspectorStrings as t } from "../strings.ts";

export interface TabSpec {
  id: string;
  label: string;
}

interface Props {
  tabs: readonly TabSpec[];
  active: string;
  onSelect: (id: string) => void;
  /** Prefix of the element ids: `<idPrefix>-tab-<id>` and `<idPrefix>-panel-<id>`. */
  idPrefix: string;
}

export const tabId = (prefix: string, id: string) => `${prefix}-tab-${id}`;
export const panelId = (prefix: string, id: string) => `${prefix}-panel-${id}`;

export function Tabs({ tabs, active, onSelect, idPrefix }: Props) {
  const refs = useRef(new Map<string, HTMLButtonElement>());
  const key = (e: KeyboardEvent<HTMLDivElement>) => {
    const i = tabs.findIndex((x) => x.id === active);
    let next = i;
    if (e.key === "ArrowRight" || e.key === "ArrowDown") next = (i + 1) % tabs.length;
    else if (e.key === "ArrowLeft" || e.key === "ArrowUp") next = (i - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    else return;
    e.preventDefault();
    const to = tabs[next];
    onSelect(to.id);
    refs.current.get(to.id)?.focus();
  };
  return (
    <div className="inspector-tabs" role="tablist" aria-label={t.tabsLabel} onKeyDown={key}>
      {tabs.map((tab) => (
        <button
          key={tab.id}
          ref={(el) => {
            if (el) refs.current.set(tab.id, el);
            else refs.current.delete(tab.id);
          }}
          type="button"
          role="tab"
          id={tabId(idPrefix, tab.id)}
          aria-selected={tab.id === active}
          aria-controls={panelId(idPrefix, tab.id)}
          tabIndex={tab.id === active ? 0 : -1}
          className="inspector-tab"
          onClick={() => onSelect(tab.id)}
        >
          {tab.label}
        </button>
      ))}
    </div>
  );
}
